use std::net::SocketAddr;
use std::path::PathBuf;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use pith_auth::CreateApiKeyRequest;
use pith_common::{ErrorCode, KeyScope, ModelId, PithError};
use pith_hardware::HardwareProbe;
use pith_model_manager::{import_local_model, ModelMetadata};
use pith_runtime::{render_chat_prompt, ChatMessage};
use pith_storage::SettingRecord;
use serde::Deserialize;

use crate::routes::authorize_request;
use crate::{error_response, generate_pairing_qr_svg, AppState};

#[derive(Debug, Deserialize)]
pub struct ImportModelPayload {
    pub file_path: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RenameKeyPayload {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct UpsertSettingPayload {
    pub value: serde_json::Value,
}

#[derive(Debug, Deserialize)]
pub struct InspectPromptPayload {
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub custom_template: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PairingQrPayload {
    #[serde(default)]
    pub api_key: Option<String>,
}

async fn require_admin(
    state: &AppState,
    headers: &HeaderMap,
    connect: Option<ConnectInfo<SocketAddr>>,
) -> Result<(), Response> {
    authorize_request(state, headers, connect, KeyScope::Admin)
        .await
        .map(|_| ())
        .map_err(|e| error_response(&e))
}

pub async fn status(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    let summary = state.db.summarize_requests().await.unwrap_or_default();
    let loaded = state.engine.loaded_model().await.map(|id| id.to_string());
    let caps = state.engine.capabilities();
    let queue = state.scheduler.snapshot();

    Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "bind_addr": state.plan.network_policy.bind_addr.to_string(),
        "base_url": state.plan.base_url(),
        "lan_enabled": state.plan.network_policy.lan_enabled,
        "lan_only_enforced": true,
        "require_auth_on_lan": state.plan.network_policy.require_auth_on_lan,
        "mdns_service": state.plan.mdns_service_type(),
        "openapi_enabled": state.plan.openapi_enabled,
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "loaded_model_id": loaded,
        "engine": caps,
        "queue": queue,
        "requests": summary,
    }))
    .into_response()
}

pub async fn hardware(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    Json(state.hardware.probe()).into_response()
}

pub async fn list_models(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.db.list_models().await {
        Ok(models) => Json(models).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn import_model(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(payload): Json<ImportModelPayload>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    let path = PathBuf::from(&payload.file_path);
    match import_local_model(&state.db, &path, payload.name).await {
        Ok(rec) => Json(rec).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn delete_model(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.db.delete_model(&id).await {
        Ok(deleted) => Json(serde_json::json!({ "deleted": deleted > 0 })).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn load_model(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    let models = match state.db.list_models().await {
        Ok(m) => m,
        Err(err) => return error_response(&err),
    };
    let Some(rec) = models.into_iter().find(|m| m.id == id) else {
        return error_response(&PithError::new(
            ErrorCode::ModelNotFound,
            format!("model '{id}' not found"),
        ));
    };
    let uuid = match rec.id.parse() {
        Ok(u) => ModelId::from_uuid(u),
        Err(_) => {
            return error_response(&PithError::new(ErrorCode::StorageError, "invalid model id"));
        }
    };
    let meta = ModelMetadata {
        id: uuid,
        name: rec.name.clone(),
        file_path: PathBuf::from(&rec.file_path),
        sha256: rec.sha256.clone(),
        size_bytes: u64::try_from(rec.size_bytes).unwrap_or(0),
        architecture: rec.architecture.clone(),
        quantization: rec.quantization.clone(),
        context_length: rec.context_length.and_then(|c| u32::try_from(c).ok()),
        chat_template: rec.chat_template.clone(),
    };
    match state.engine.load_model(&meta).await {
        Ok(()) => Json(serde_json::json!({ "loaded": true, "model_id": rec.id })).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn unload_model(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.engine.unload_model().await {
        Ok(()) => Json(serde_json::json!({ "loaded": false })).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn list_keys(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.auth.list_keys().await {
        Ok(keys) => Json(
            keys.into_iter()
                .map(|k| {
                    serde_json::json!({
                        "id": k.id,
                        "name": k.name,
                        "key_prefix": k.key_prefix,
                        "hash_algorithm": k.hash_algorithm,
                        "scopes": serde_json::from_str::<serde_json::Value>(&k.scopes_json).unwrap_or_default(),
                        "rpm_limit": k.rpm_limit,
                        "tpm_limit": k.tpm_limit,
                        "expires_at": k.expires_at,
                        "revoked_at": k.revoked_at,
                        "last_used_at": k.last_used_at,
                        "total_requests": k.total_requests,
                        "total_tokens": k.total_tokens,
                        "created_at": k.created_at,
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn create_key(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(req): Json<CreateApiKeyRequest>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.auth.create_key(req).await {
        Ok(created) => Json(serde_json::json!({
            "id": created.record.id,
            "name": created.record.name,
            "key_prefix": created.record.key_prefix,
            // Returned strictly once at creation; never stored in plaintext.
            "secret_once": created.plaintext_key.expose(),
            "created_at": created.record.created_at,
        }))
        .into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn rename_key(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<RenameKeyPayload>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.auth.rename_key(&id, &payload.name).await {
        Ok(updated) => Json(serde_json::json!({ "updated": updated })).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn revoke_key(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.auth.revoke_key(&id).await {
        Ok(revoked) => Json(serde_json::json!({ "revoked": revoked })).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn list_logs(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.db.summarize_requests().await {
        Ok(summary) => Json(serde_json::json!({
            "summary": summary,
            "note": "Prompt and response bodies are never logged by default.",
        }))
        .into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn clear_history(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    match state.db.clear_request_history().await {
        Ok(deleted) => Json(serde_json::json!({ "cleared": deleted })).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn list_settings(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    Json(serde_json::json!({
        "lan_only_enforced": true,
        "bind_addr": state.plan.network_policy.bind_addr.to_string(),
        "lan_enabled": state.plan.network_policy.lan_enabled,
        "require_auth_on_lan": state.plan.network_policy.require_auth_on_lan,
        "models_dir": state.models_dir.display().to_string(),
    }))
    .into_response()
}

pub async fn upsert_setting(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Json(payload): Json<UpsertSettingPayload>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    if key == "lan_only_enforced" {
        return error_response(&PithError::new(
            ErrorCode::PublicNetworkForbidden,
            "lan_only_enforced cannot be modified",
        ));
    }
    let value_json = payload.value.to_string();
    match state
        .db
        .upsert_setting(&SettingRecord {
            key: key.clone(),
            value_json,
            updated_at: Utc::now().to_rfc3339(),
        })
        .await
    {
        Ok(()) => Json(serde_json::json!({ "saved": true, "key": key })).into_response(),
        Err(err) => error_response(&err),
    }
}

pub async fn inspect_prompt(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(payload): Json<InspectPromptPayload>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    let (rendered, approx_tokens) =
        render_chat_prompt(&payload.messages, payload.custom_template.as_deref());
    Json(serde_json::json!({
        "rendered_prompt": rendered,
        "estimated_tokens": approx_tokens,
        "token_count_mode": "approximate_4_chars_per_token",
    }))
    .into_response()
}

pub async fn pairing_qr(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(payload): Json<PairingQrPayload>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers, connect).await {
        return resp;
    }
    let url = state.plan.base_url();
    match generate_pairing_qr_svg(&url, payload.api_key.as_deref()) {
        Ok(svg) => Json(serde_json::json!({
            "base_url": url,
            "lan_only": true,
            "svg": svg,
        }))
        .into_response(),
        Err(err) => error_response(&err),
    }
}
