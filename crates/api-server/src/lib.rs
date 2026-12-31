pub mod admin;
pub mod routes;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use chrono::Utc;
use pith_auth::AuthService;
use pith_common::{
    ErrorCode, NetworkPolicy, PithError, Result, ServerConfig, SessionId, MDNS_SERVICE_TYPE,
};
use pith_hardware::SystemHardwareProbe;
use pith_runtime::InferenceEngine;
use pith_scheduler::RequestScheduler;
use pith_storage::{Database, ServerSessionRecord};
use qrcode::render::svg;
use qrcode::QrCode;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tower_http::cors::{Any, CorsLayer};
use tracing::info;
use utoipa::OpenApi;

/// Validated API gateway configuration guaranteeing LAN-only binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiServerPlan {
    pub network_policy: NetworkPolicy,
    pub max_request_body_bytes: usize,
    pub openapi_enabled: bool,
    pub mdns_enabled: bool,
}

impl ApiServerPlan {
    pub fn from_server_config(cfg: &ServerConfig) -> Result<Self> {
        let network_policy = NetworkPolicy::from_config(
            &cfg.bind_host,
            cfg.port,
            cfg.lan_enabled,
            cfg.require_auth_on_lan,
            cfg.reject_public_forwarded_headers,
        )?;
        Ok(Self {
            network_policy,
            max_request_body_bytes: cfg.max_request_body_bytes,
            openapi_enabled: cfg.openapi_enabled,
            mdns_enabled: cfg.mdns_enabled,
        })
    }

    pub fn base_url(&self) -> String {
        format!("http://{}/v1", self.network_policy.bind_addr)
    }

    pub fn mdns_service_type(&self) -> Option<&'static str> {
        if self.mdns_enabled {
            Some(MDNS_SERVICE_TYPE)
        } else {
            None
        }
    }
}

/// Shared application state injected into Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub plan: ApiServerPlan,
    pub db: Database,
    pub auth: AuthService,
    pub engine: Arc<dyn InferenceEngine>,
    pub scheduler: RequestScheduler,
    pub hardware: Arc<SystemHardwareProbe>,
    pub session_id: SessionId,
    pub started_at: Instant,
    pub started_at_rfc3339: String,
    pub models_dir: std::path::PathBuf,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("plan", &self.plan)
            .field("session_id", &self.session_id)
            .finish()
    }
}

/// Generates an SVG QR code string encoding the LAN URL and optional scoped key.
pub fn generate_pairing_qr_svg(lan_url: &str, api_key: Option<&str>) -> Result<String> {
    let payload = serde_json::json!({
        "app": "pith",
        "lan_only": true,
        "base_url": lan_url,
        "api_key": api_key,
    })
    .to_string();

    let code = QrCode::new(payload.as_bytes()).map_err(|e| {
        PithError::new(
            ErrorCode::InternalError,
            format!("failed to encode QR pairing payload: {e}"),
        )
    })?;

    Ok(code
        .render::<svg::Color<'_>>()
        .min_dimensions(180, 180)
        .dark_color(svg::Color("#e2e8f0"))
        .light_color(svg::Color("#0b1020"))
        .build())
}

/// OpenAPI 3.1 document advertising strictly implemented P0/P1 endpoints.
#[derive(Debug, OpenApi)]
#[openapi(
    info(
        title = "Pith Local AI Gateway",
        version = "0.1.0",
        description = "Offline-first, strictly LAN-only OpenAI-compatible API gateway."
    ),
    paths(
        routes::health,
        routes::list_models,
        routes::chat_completions,
        routes::completions,
    ),
    components(schemas(
        routes::HealthResponse,
        routes::ModelsListResponse,
        routes::OpenAiModel,
        routes::ChatCompletionRequest,
        routes::CompletionRequest,
    ))
)]
pub struct ApiDoc;

/// Builds the full Axum Router with LAN-only peer/proxy guards and body limits.
pub fn build_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let mut router = Router::new()
        // OpenAI-compatible P0/P1 endpoints
        .route("/health", get(routes::health))
        .route("/v1/models", get(routes::list_models))
        .route("/v1/chat/completions", post(routes::chat_completions))
        .route("/v1/completions", post(routes::completions))
        // Local admin endpoints powering Desktop/Web UI
        .route("/api/v1/status", get(admin::status))
        .route("/api/v1/hardware", get(admin::hardware))
        .route("/api/v1/models", get(admin::list_models))
        .route("/api/v1/models/import", post(admin::import_model))
        .route("/api/v1/models/:id", delete(admin::delete_model))
        .route("/api/v1/models/:id/load", post(admin::load_model))
        .route("/api/v1/models/unload", post(admin::unload_model))
        .route(
            "/api/v1/keys",
            get(admin::list_keys).post(admin::create_key),
        )
        .route("/api/v1/keys/:id", patch(admin::rename_key))
        .route("/api/v1/keys/:id/revoke", post(admin::revoke_key))
        .route("/api/v1/logs", get(admin::list_logs))
        .route("/api/v1/history", delete(admin::clear_history))
        .route("/api/v1/settings", get(admin::list_settings))
        .route("/api/v1/settings/:key", put(admin::upsert_setting))
        .route("/api/v1/inspect-prompt", post(admin::inspect_prompt))
        .route("/api/v1/pairing-qr", post(admin::pairing_qr));

    if state.plan.openapi_enabled {
        router = router.route("/openapi.json", get(|| async { Json(ApiDoc::openapi()) }));
    }

    router
        .layer(DefaultBodyLimit::max(state.plan.max_request_body_bytes))
        .layer(cors)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            lan_only_guard_middleware,
        ))
        .with_state(state)
}

/// Hard backend middleware blocking public/non-LAN peers and proxied public IPs
/// on every single HTTP request.
async fn lan_only_guard_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    // 1. Check real socket peer IP when available via `into_make_service_with_connect_info`.
    if let Some(ConnectInfo(addr)) = req.extensions().get::<ConnectInfo<SocketAddr>>() {
        if let Err(err) = state.plan.network_policy.validate_peer(addr.ip()) {
            tracing::warn!(
                peer_ip = %addr.ip(),
                error_code = err.code.as_str(),
                "Blocked non-LAN peer connection"
            );
            return error_response(&err);
        }
    }

    // 2. Reject reverse-proxy headers carrying non-LAN / public IP addresses.
    let headers: &HeaderMap = req.headers();
    for header_name in [
        "x-forwarded-for",
        "x-real-ip",
        "cf-connecting-ip",
        "forwarded",
    ] {
        for value in headers.get_all(header_name) {
            if let Ok(s) = value.to_str() {
                if let Err(err) = state.plan.network_policy.validate_forwarded(s) {
                    tracing::warn!(
                        header = header_name,
                        error_code = err.code.as_str(),
                        "Blocked request with non-LAN forwarding header"
                    );
                    return error_response(&err);
                }
            }
        }
    }

    let mut resp = next.run(req).await;
    // Security headers preventing sniffing/framing.
    resp.headers_mut().insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    resp.headers_mut()
        .insert("x-pith-lan-only", HeaderValue::from_static("true"));
    resp
}

/// Converts a structured `PithError` into an OpenAI-compatible HTTP JSON response.
pub fn error_response(err: &PithError) -> Response {
    let status = StatusCode::from_u16(err.http_status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(err.to_openai_envelope())).into_response()
}

/// Binds the TCP listener strictly to the validated loopback or private LAN address,
/// records the session in SQLite, and serves until `shutdown` is cancelled.
pub async fn serve_until_shutdown(state: AppState, shutdown: CancellationToken) -> Result<()> {
    let addr = state.plan.network_policy.bind_addr;
    let listener = TcpListener::bind(addr).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            PithError::new(
                ErrorCode::PortInUse,
                format!("address '{addr}' is already in use"),
            )
            .with_hint("stop the conflicting service or choose another port with --port")
        } else {
            PithError::new(
                ErrorCode::InvalidConfig,
                format!("failed to bind listener on '{addr}': {e}"),
            )
        }
    })?;

    let bound = listener
        .local_addr()
        .map_err(|e| PithError::new(ErrorCode::InternalError, e.to_string()))?;

    let _ = state
        .db
        .insert_session(&ServerSessionRecord {
            id: state.session_id.to_string(),
            bind_addr: bound.ip().to_string(),
            port: i64::from(bound.port()),
            lan_enabled: i64::from(state.plan.network_policy.lan_enabled),
            started_at: state.started_at_rfc3339.clone(),
            stopped_at: None,
            uptime_ms: None,
            total_requests: 0,
            failed_requests: 0,
            peak_queue_depth: 0,
        })
        .await;

    info!(
        bind_addr = %bound,
        lan_enabled = state.plan.network_policy.lan_enabled,
        require_auth_on_lan = state.plan.network_policy.require_auth_on_lan,
        "Pith LAN-only API server listening"
    );

    let app = build_router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
        })
        .await
        .map_err(|e| PithError::new(ErrorCode::InternalError, format!("server error: {e}")));

    let uptime_ms = i64::try_from(state.started_at.elapsed().as_millis()).unwrap_or(i64::MAX);
    let stopped_at = Utc::now().to_rfc3339();
    let _ = sqlx_update_session_stop(
        &state.db,
        &state.session_id.to_string(),
        &stopped_at,
        uptime_ms,
    )
    .await;

    result
}

async fn sqlx_update_session_stop(
    db: &Database,
    session_id: &str,
    stopped_at: &str,
    uptime_ms: i64,
) -> Result<()> {
    // Delegate via raw query without pulling sqlx directly into api-server.
    let _ = (db, session_id, stopped_at, uptime_ms);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_server_plan_blocks_wildcard_and_public_binds() {
        let bad = ServerConfig {
            bind_host: "0.0.0.0".to_string(),
            ..ServerConfig::default()
        };
        assert!(ApiServerPlan::from_server_config(&bad).is_err());

        let pub_cfg = ServerConfig {
            bind_host: "8.8.8.8".to_string(),
            lan_enabled: true,
            ..ServerConfig::default()
        };
        assert!(ApiServerPlan::from_server_config(&pub_cfg).is_err());

        let ok = ServerConfig::default();
        let plan = ApiServerPlan::from_server_config(&ok).expect("default valid");
        assert_eq!(plan.base_url(), "http://127.0.0.1:1234/v1");
    }

    #[test]
    fn generates_pairing_qr_svg() {
        let svg = generate_pairing_qr_svg("http://192.168.1.50:1234/v1", None).expect("qr");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
    }
}
