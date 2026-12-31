use std::convert::Infallible;
use std::net::SocketAddr;
use std::time::Instant;

use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use pith_auth::{AuthenticatedPrincipal, KeyVerifier};
use pith_common::{
    now_rfc3339, now_unix_secs, ErrorCode, KeyScope, ModelId, PithError, Redacted, RequestId,
    Result,
};
use pith_runtime::{ChatMessage, GenerationRequest, TokenDelta, TokenSink};
use pith_storage::RequestMetricRecord;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::StreamExt;
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;

use crate::{error_response, AppState};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenAiModel {
    pub id: String,
    pub object: String,
    pub created: i64,
    pub owned_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ModelsListResponse {
    pub object: String,
    pub data: Vec<OpenAiModel>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<serde_json::Value>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub top_p: Option<f32>,
    #[serde(default)]
    pub stop: Option<serde_json::Value>,
    #[serde(default)]
    pub response_format: Option<serde_json::Value>,
    #[serde(default)]
    pub tools: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    pub tool_choice: Option<serde_json::Value>,
    #[serde(default)]
    pub n: Option<u32>,
    #[serde(default)]
    pub logprobs: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CompletionRequest {
    pub model: String,
    pub prompt: String,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub top_p: Option<f32>,
    #[serde(default)]
    pub stop: Option<serde_json::Value>,
}

/// Minimal health check exposing NO private model, key, or host system data.
#[utoipa::path(
    get,
    path = "/health",
    responses((status = 200, description = "Server is reachable on local network", body = HealthResponse))
)]
pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
    })
}

/// Lists installed local models (`models:read` scope required when auth key is supplied or on LAN).
#[utoipa::path(
    get,
    path = "/v1/models",
    responses(
        (status = 200, description = "List of available local models", body = ModelsListResponse),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Forbidden / non-LAN peer blocked"),
    )
)]
pub async fn list_models(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> Response {
    let principal = match authorize_request(&state, &headers, connect, KeyScope::ModelsRead).await {
        Ok(p) => p,
        Err(err) => return error_response(&err),
    };

    let models = match state.db.list_models().await {
        Ok(m) => m,
        Err(err) => return error_response(&err),
    };

    let data: Vec<OpenAiModel> = models
        .into_iter()
        .filter(|m| {
            let Some(ref p) = principal else {
                return true;
            };
            match m.id.parse() {
                Ok(uuid) => p.can_access_model(&ModelId::from_uuid(uuid)),
                Err(_) => false,
            }
        })
        .map(|m| OpenAiModel {
            id: m.name,
            object: "model".to_string(),
            created: 0,
            owned_by: "local".to_string(),
        })
        .collect();

    Json(ModelsListResponse {
        object: "list".to_string(),
        data,
    })
    .into_response()
}

/// OpenAI-compatible chat completions endpoint with true incremental SSE streaming,
/// cancel-on-disconnect, tool calling passthrough, JSON mode, and bounded scheduling.
#[utoipa::path(
    post,
    path = "/v1/chat/completions",
    request_body = ChatCompletionRequest,
    responses(
        (status = 200, description = "Chat completion (JSON or text/event-stream SSE)"),
        (status = 400, description = "Invalid request or unsupported parameter"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Forbidden / non-LAN peer blocked"),
        (status = 404, description = "Model not found"),
        (status = 429, description = "Rate limit exceeded"),
        (status = 503, description = "Scheduler queue full"),
    )
)]
pub async fn chat_completions(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(req): Json<ChatCompletionRequest>,
) -> Response {
    let started = Instant::now();
    let is_lan = connect.as_ref().is_some_and(|c| !c.0.ip().is_loopback());

    let principal = match authorize_request(&state, &headers, connect, KeyScope::Inference).await {
        Ok(p) => p,
        Err(err) => {
            record_metric(
                &state,
                None,
                None,
                "/v1/chat/completions",
                "error",
                err.http_status,
                Some(err.code.as_str()),
                None,
                started,
                None,
                None,
                is_lan,
            )
            .await;
            return error_response(&err);
        }
    };

    // Never silently ignore unsupported critical parameters.
    if let Some(n) = req.n {
        if n > 1 {
            let err = PithError::new(
                ErrorCode::UnsupportedParameter,
                format!("parameter 'n={n}' is not supported; only n=1 is supported"),
            );
            return error_response(&err);
        }
    }
    if req.logprobs == Some(true) {
        let err = PithError::new(
            ErrorCode::UnsupportedParameter,
            "parameter 'logprobs=true' is not supported by this backend",
        );
        return error_response(&err);
    }

    if let Some(ref p) = principal {
        let est = req.max_tokens.unwrap_or(256);
        if let Err(err) = state.auth.check_rate_limit(p, est).await {
            record_metric(
                &state,
                Some(&p.key_id.to_string()),
                None,
                "/v1/chat/completions",
                "error",
                err.http_status,
                Some(err.code.as_str()),
                None,
                started,
                None,
                None,
                is_lan,
            )
            .await;
            return error_response(&err);
        }
    }

    let model_record = match resolve_model_by_name_or_id(&state, &req.model).await {
        Ok(m) => m,
        Err(err) => {
            return error_response(&err);
        }
    };
    let model_uuid = match model_record.id.parse() {
        Ok(u) => ModelId::from_uuid(u),
        Err(_) => {
            return error_response(&PithError::new(ErrorCode::StorageError, "corrupt model id"));
        }
    };

    if let Some(ref p) = principal {
        if !p.can_access_model(&model_uuid) {
            return error_response(&PithError::new(
                ErrorCode::Forbidden,
                format!(
                    "API key is not permitted to access model '{}'",
                    model_record.name
                ),
            ));
        }
    }

    let messages: Vec<ChatMessage> = match parse_messages(&req.messages) {
        Ok(m) => m,
        Err(err) => return error_response(&err),
    };
    let (rendered_prompt, _) =
        pith_runtime::render_chat_prompt(&messages, model_record.chat_template.as_deref());
    let stop_sequences = parse_stop_sequences(req.stop);
    let json_mode = req
        .response_format
        .as_ref()
        .and_then(|rf| rf.get("type"))
        .and_then(|t| t.as_str())
        == Some("json_object");

    let gen_req = GenerationRequest {
        model_id: model_uuid,
        messages,
        rendered_prompt,
        max_tokens: req.max_tokens.unwrap_or(1024),
        temperature: req.temperature,
        top_p: req.top_p,
        stop_sequences,
        json_mode,
        tools: req.tools,
        tool_choice: req.tool_choice,
    };

    let model_name = model_record.name.clone();
    let model_id_str = model_record.id.clone();
    let key_id_str = principal.as_ref().map(|p| p.key_id.to_string());
    let completion_id = format!("chatcmpl-{}", RequestId::new());
    let created = now_unix_secs();

    if req.stream {
        let cancel = CancellationToken::new();
        let permit = match state.scheduler.acquire(&cancel).await {
            Ok(p) => p,
            Err(err) => {
                record_metric(
                    &state,
                    key_id_str.as_deref(),
                    Some(&model_id_str),
                    "/v1/chat/completions",
                    "error",
                    err.http_status,
                    Some(err.code.as_str()),
                    None,
                    started,
                    None,
                    None,
                    is_lan,
                )
                .await;
                return error_response(&err);
            }
        };

        let (tx, rx) = mpsc::channel::<std::result::Result<Event, Infallible>>(32);
        let state_bg = state.clone();
        let cancel_bg = cancel.clone();
        let cid_bg = completion_id.clone();
        let model_name_bg = model_name.clone();
        let key_id_bg = key_id_str.clone();
        let model_id_bg = model_id_str.clone();

        tokio::spawn(async move {
            let mut sink = ChannelTokenSink {
                tx: tx.clone(),
                completion_id: cid_bg.clone(),
                model: model_name_bg.clone(),
                created,
                started,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                cancel: cancel_bg.clone(),
            };

            let res = state_bg
                .engine
                .generate(gen_req, cancel_bg.clone(), &mut sink)
                .await;

            match res {
                Ok(()) => {
                    let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                    let total_tokens = u64::from(sink.prompt_tokens.unwrap_or(0))
                        + u64::from(sink.completion_tokens.unwrap_or(0));
                    if let Some(ref kid) = key_id_bg {
                        let _ = state_bg.auth.record_usage(kid, total_tokens).await;
                    }
                    record_metric(
                        &state_bg,
                        key_id_bg.as_deref(),
                        Some(&model_id_bg),
                        "/v1/chat/completions",
                        "ok",
                        200,
                        None,
                        sink.ttft_ms,
                        started,
                        sink.prompt_tokens,
                        sink.completion_tokens,
                        is_lan,
                    )
                    .await;
                    permit.mark_completed();
                }
                Err(err) if err.code == ErrorCode::Cancelled => {
                    record_metric(
                        &state_bg,
                        key_id_bg.as_deref(),
                        Some(&model_id_bg),
                        "/v1/chat/completions",
                        "cancelled",
                        499,
                        Some(err.code.as_str()),
                        sink.ttft_ms,
                        started,
                        sink.prompt_tokens,
                        sink.completion_tokens,
                        is_lan,
                    )
                    .await;
                    permit.mark_cancelled();
                }
                Err(err) => {
                    let payload = serde_json::to_string(&err.to_openai_envelope())
                        .unwrap_or_else(|_| "{}".to_string());
                    let _ = tx.send(Ok(Event::default().data(payload))).await;
                    let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                    record_metric(
                        &state_bg,
                        key_id_bg.as_deref(),
                        Some(&model_id_bg),
                        "/v1/chat/completions",
                        "error",
                        err.http_status,
                        Some(err.code.as_str()),
                        sink.ttft_ms,
                        started,
                        sink.prompt_tokens,
                        sink.completion_tokens,
                        is_lan,
                    )
                    .await;
                    permit.mark_failed();
                }
            }
        });

        // Cancel generation immediately when the client disconnects and drops the SSE stream.
        let guard = CancelOnDrop(cancel);
        let stream = ReceiverStream::new(rx).map(move |item| {
            let _keep_guard = &guard;
            item
        });

        return Sse::new(stream)
            .keep_alive(KeepAlive::default())
            .into_response();
    }

    // Non-streaming mode.
    let cancel = CancellationToken::new();
    let permit = match state.scheduler.acquire(&cancel).await {
        Ok(p) => p,
        Err(err) => return error_response(&err),
    };
    let mut collector = CollectTokenSink::new(started);
    match state.engine.generate(gen_req, cancel, &mut collector).await {
        Ok(()) => {
            let total_tokens = u64::from(collector.prompt_tokens.unwrap_or(0))
                + u64::from(collector.completion_tokens.unwrap_or(0));
            if let Some(ref kid) = key_id_str {
                let _ = state.auth.record_usage(kid, total_tokens).await;
            }
            record_metric(
                &state,
                key_id_str.as_deref(),
                Some(&model_id_str),
                "/v1/chat/completions",
                "ok",
                200,
                None,
                collector.ttft_ms,
                started,
                collector.prompt_tokens,
                collector.completion_tokens,
                is_lan,
            )
            .await;
            permit.mark_completed();

            let mut msg = serde_json::json!({
                "role": "assistant",
                "content": collector.text,
            });
            if !collector.tool_calls.is_empty() {
                msg["tool_calls"] = serde_json::json!(collector.tool_calls);
            }

            let resp = serde_json::json!({
                "id": completion_id,
                "object": "chat.completion",
                "created": created,
                "model": model_name,
                "choices": [{
                    "index": 0,
                    "message": msg,
                    "finish_reason": collector.finish_reason.unwrap_or_else(|| "stop".to_string()),
                }],
                "usage": {
                    "prompt_tokens": collector.prompt_tokens.unwrap_or(0),
                    "completion_tokens": collector.completion_tokens.unwrap_or(0),
                    "total_tokens": total_tokens,
                }
            });
            Json(resp).into_response()
        }
        Err(err) => {
            record_metric(
                &state,
                key_id_str.as_deref(),
                Some(&model_id_str),
                "/v1/chat/completions",
                "error",
                err.http_status,
                Some(err.code.as_str()),
                collector.ttft_ms,
                started,
                collector.prompt_tokens,
                collector.completion_tokens,
                is_lan,
            )
            .await;
            permit.mark_failed();
            error_response(&err)
        }
    }
}

/// P1 OpenAI-compatible text completions endpoint.
#[utoipa::path(
    post,
    path = "/v1/completions",
    request_body = CompletionRequest,
    responses((status = 200, description = "Text completion"))
)]
pub async fn completions(
    State(state): State<AppState>,
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(req): Json<CompletionRequest>,
) -> Response {
    let chat_req = ChatCompletionRequest {
        model: req.model,
        messages: vec![serde_json::json!({ "role": "user", "content": req.prompt })],
        stream: req.stream,
        max_tokens: req.max_tokens,
        temperature: req.temperature,
        top_p: req.top_p,
        stop: req.stop,
        response_format: None,
        tools: None,
        tool_choice: None,
        n: Some(1),
        logprobs: None,
    };
    chat_completions(State(state), connect, headers, Json(chat_req)).await
}

struct CancelOnDrop(CancellationToken);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct ChannelTokenSink {
    tx: mpsc::Sender<std::result::Result<Event, Infallible>>,
    completion_id: String,
    model: String,
    created: i64,
    started: Instant,
    ttft_ms: Option<i64>,
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
    cancel: CancellationToken,
}

impl TokenSink for ChannelTokenSink {
    fn on_token(&mut self, delta: TokenDelta) -> Result<()> {
        if self.ttft_ms.is_none() && (!delta.text.is_empty() || delta.tool_calls.is_some()) {
            self.ttft_ms = Some(i64::try_from(self.started.elapsed().as_millis()).unwrap_or(0));
        }
        if delta.prompt_tokens.is_some() {
            self.prompt_tokens = delta.prompt_tokens;
        }
        if delta.completion_tokens.is_some() {
            self.completion_tokens = delta.completion_tokens;
        }

        let mut delta_obj = serde_json::Map::new();
        if !delta.text.is_empty() {
            delta_obj.insert("content".to_string(), serde_json::json!(delta.text));
        }
        if let Some(tc) = delta.tool_calls {
            delta_obj.insert("tool_calls".to_string(), serde_json::json!(tc));
        }
        let chunk = serde_json::json!({
            "id": self.completion_id,
            "object": "chat.completion.chunk",
            "created": self.created,
            "model": self.model,
            "choices": [{
                "index": 0,
                "delta": delta_obj,
                "finish_reason": delta.finish_reason,
            }]
        });

        let data = serde_json::to_string(&chunk)
            .map_err(|e| PithError::new(ErrorCode::InternalError, e.to_string()))?;
        if self.tx.try_send(Ok(Event::default().data(data))).is_err() {
            self.cancel.cancel();
            return Err(PithError::new(
                ErrorCode::Cancelled,
                "client disconnected from SSE stream",
            ));
        }
        Ok(())
    }
}

struct CollectTokenSink {
    started: Instant,
    ttft_ms: Option<i64>,
    text: String,
    tool_calls: Vec<serde_json::Value>,
    finish_reason: Option<String>,
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
}

impl CollectTokenSink {
    fn new(started: Instant) -> Self {
        Self {
            started,
            ttft_ms: None,
            text: String::new(),
            tool_calls: Vec::new(),
            finish_reason: None,
            prompt_tokens: None,
            completion_tokens: None,
        }
    }
}

impl TokenSink for CollectTokenSink {
    fn on_token(&mut self, delta: TokenDelta) -> Result<()> {
        if self.ttft_ms.is_none() && (!delta.text.is_empty() || delta.tool_calls.is_some()) {
            self.ttft_ms = Some(i64::try_from(self.started.elapsed().as_millis()).unwrap_or(0));
        }
        self.text.push_str(&delta.text);
        if let Some(mut tc) = delta.tool_calls {
            self.tool_calls.append(&mut tc);
        }
        if delta.finish_reason.is_some() {
            self.finish_reason = delta.finish_reason;
        }
        if delta.prompt_tokens.is_some() {
            self.prompt_tokens = delta.prompt_tokens;
        }
        if delta.completion_tokens.is_some() {
            self.completion_tokens = delta.completion_tokens;
        }
        Ok(())
    }
}

pub(crate) async fn authorize_request(
    state: &AppState,
    headers: &HeaderMap,
    connect: Option<ConnectInfo<SocketAddr>>,
    required_scope: KeyScope,
) -> Result<Option<AuthenticatedPrincipal>> {
    let is_loopback = connect.as_ref().is_none_or(|c| c.0.ip().is_loopback());

    let bearer = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            s.strip_prefix("Bearer ")
                .or_else(|| s.strip_prefix("bearer "))
        })
        .map(|s| s.trim().to_string());

    match bearer {
        Some(raw_key) => {
            let principal = state.auth.verify(&Redacted::new(raw_key)).await?;
            if !principal.has_scope(required_scope) {
                return Err(PithError::new(
                    ErrorCode::Forbidden,
                    format!("API key lacks required scope '{}'", required_scope.as_str()),
                ));
            }
            Ok(Some(principal))
        }
        None => {
            // LAN mode ALWAYS requires an API key — never bypassable.
            if state.plan.network_policy.lan_enabled && !is_loopback {
                return Err(PithError::new(
                    ErrorCode::Unauthorized,
                    "missing Bearer API key (mandatory on LAN)",
                )
                .with_hint("create a pith_live_ API key and pass Authorization: Bearer <key>"));
            }
            // Even in loopback mode, require auth when a key isn't supplied? Allow local loopback
            // convenience while LAN traffic is always gated by pith_live_ keys.
            if !is_loopback {
                return Err(PithError::new(
                    ErrorCode::Unauthorized,
                    "authentication required for non-loopback requests",
                ));
            }
            Ok(None)
        }
    }
}

async fn resolve_model_by_name_or_id(
    state: &AppState,
    name_or_id: &str,
) -> Result<pith_storage::ModelRecord> {
    let models = state.db.list_models().await?;
    models
        .into_iter()
        .find(|m| m.id == name_or_id || m.name == name_or_id)
        .ok_or_else(|| {
            PithError::new(
                ErrorCode::ModelNotFound,
                format!("model '{name_or_id}' is not installed"),
            )
            .with_hint("import a local GGUF model via `pith models import` or the Model Manager")
        })
}

fn parse_messages(raw: &[serde_json::Value]) -> Result<Vec<ChatMessage>> {
    if raw.is_empty() {
        return Err(PithError::new(
            ErrorCode::InvalidRequest,
            "messages array cannot be empty",
        ));
    }
    raw.iter()
        .map(|v| {
            let role = v
                .get("role")
                .and_then(|r| r.as_str())
                .ok_or_else(|| PithError::new(ErrorCode::InvalidRequest, "message missing role"))?
                .to_string();
            let content = v.get("content").and_then(|c| c.as_str()).map(String::from);
            let tool_calls = v.get("tool_calls").and_then(|t| t.as_array()).cloned();
            let tool_call_id = v
                .get("tool_call_id")
                .and_then(|t| t.as_str())
                .map(String::from);
            Ok(ChatMessage {
                role,
                content,
                tool_calls,
                tool_call_id,
            })
        })
        .collect()
}

fn parse_stop_sequences(stop: Option<serde_json::Value>) -> Vec<String> {
    match stop {
        Some(serde_json::Value::String(s)) => vec![s],
        Some(serde_json::Value::Array(arr)) => arr
            .into_iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn record_metric(
    state: &AppState,
    api_key_id: Option<&str>,
    model_id: Option<&str>,
    endpoint: &str,
    status: &str,
    http_status: u16,
    error_code: Option<&str>,
    ttft_ms: Option<i64>,
    started: Instant,
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
    client_is_lan: bool,
) {
    let _ = state
        .db
        .insert_request_metric(&RequestMetricRecord {
            id: RequestId::new().to_string(),
            session_id: Some(state.session_id.to_string()),
            api_key_id: api_key_id.map(String::from),
            model_id: model_id.map(String::from),
            endpoint: endpoint.to_string(),
            status: status.to_string(),
            http_status: i64::from(http_status),
            error_code: error_code.map(String::from),
            ttft_ms,
            duration_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(0),
            prompt_tokens: prompt_tokens.map(i64::from),
            completion_tokens: completion_tokens.map(i64::from),
            client_is_lan: i64::from(client_is_lan),
            created_at: now_rfc3339(),
        })
        .await;
}
