use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use pith_common::{ErrorCode, ModelId, PithError, Result};
use pith_hardware::AccelerationBackend;
use pith_model_manager::ModelMetadata;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// Chat message used for prompt rendering and inference.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub tool_calls: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
}

/// Generation parameters forwarded to the inference engine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GenerationRequest {
    pub model_id: ModelId,
    pub messages: Vec<ChatMessage>,
    pub rendered_prompt: String,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub stop_sequences: Vec<String>,
    pub json_mode: bool,
    pub tools: Option<Vec<serde_json::Value>>,
    pub tool_choice: Option<serde_json::Value>,
}

/// Token delta produced during incremental generation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenDelta {
    pub text: String,
    pub tool_calls: Option<Vec<serde_json::Value>>,
    pub is_final: bool,
    pub finish_reason: Option<String>,
    pub prompt_tokens: Option<u32>,
    pub completion_tokens: Option<u32>,
}

/// Capabilities reported honestly by an active inference backend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EngineCapabilities {
    pub backend: AccelerationBackend,
    pub backend_name: String,
    pub supports_streaming: bool,
    pub supports_json_mode: bool,
    pub supports_tool_calling: bool,
    pub supports_kv_cache_reuse: bool,
}

/// Callback sink receiving incremental token deltas.
pub trait TokenSink: Send {
    fn on_token(&mut self, delta: TokenDelta) -> Result<()>;
}

/// Abstraction over local inference engines (`llama.cpp` loopback worker adapter).
#[async_trait]
pub trait InferenceEngine: Send + Sync {
    fn capabilities(&self) -> EngineCapabilities;
    async fn loaded_model(&self) -> Option<ModelId>;
    async fn load_model(&self, model: &ModelMetadata) -> Result<()>;
    async fn unload_model(&self) -> Result<()>;
    async fn generate(
        &self,
        request: GenerationRequest,
        cancel: CancellationToken,
        sink: &mut dyn TokenSink,
    ) -> Result<()>;
}

/// Renders messages into a clean ChatML-compatible prompt preview and estimates token count
/// for the Playground Prompt/Token Inspector.
pub fn render_chat_prompt(
    messages: &[ChatMessage],
    custom_template: Option<&str>,
) -> (String, u32) {
    let mut rendered = String::new();
    if let Some(tpl) = custom_template {
        if !tpl.trim().is_empty() {
            rendered.push_str(&format!("<!-- template_present: {} chars -->\n", tpl.len()));
        }
    }
    for msg in messages {
        rendered.push_str("<|im_start|>");
        rendered.push_str(&msg.role);
        rendered.push('\n');
        if let Some(content) = &msg.content {
            rendered.push_str(content);
        }
        if let Some(calls) = &msg.tool_calls {
            if let Ok(json) = serde_json::to_string(calls) {
                rendered.push_str(&json);
            }
        }
        rendered.push_str("\n<|im_end|>\n");
    }
    rendered.push_str("<|im_start|>assistant\n");
    // Honest approximate estimate (~4 chars/token) when tokenizer is not loaded in-process.
    let approx_tokens = ((rendered.chars().count() as u32) / 4).max(1);
    (rendered, approx_tokens)
}

#[derive(Debug)]
struct ActiveWorker {
    model_id: ModelId,
    port: u16,
    child: Child,
}

impl Drop for ActiveWorker {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Real `llama.cpp` adapter spawning a user-installed `llama-server` strictly
/// bound to `127.0.0.1` on an ephemeral port (never exposed to LAN or internet).
#[derive(Debug)]
pub struct LlamaServerEngine {
    binary_path: PathBuf,
    context_size: u32,
    threads: Option<u16>,
    client: reqwest::Client,
    active: Arc<RwLock<Option<ActiveWorker>>>,
}

impl LlamaServerEngine {
    pub fn new(binary_path: PathBuf, context_size: u32, threads: Option<u16>) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy() // Never route loopback inference traffic through an HTTP proxy.
            .timeout(Duration::from_secs(600))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            binary_path,
            context_size,
            threads,
            client,
            active: Arc::new(RwLock::new(None)),
        }
    }

    /// Searches `PATH` for a real `llama-server` executable without failing.
    pub fn detect_binary() -> Option<PathBuf> {
        let name = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join(name))
                .find(|candidate| candidate.is_file())
        })
    }

    fn pick_loopback_port() -> Result<u16> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| {
            PithError::new(
                ErrorCode::PortInUse,
                format!("failed to reserve loopback worker port: {e}"),
            )
        })?;
        listener
            .local_addr()
            .map(|a| a.port())
            .map_err(|e| PithError::new(ErrorCode::InternalError, e.to_string()))
    }
}

#[async_trait]
impl InferenceEngine for LlamaServerEngine {
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            backend: AccelerationBackend::Cpu,
            backend_name: "llama.cpp (llama-server loopback)".to_string(),
            supports_streaming: true,
            supports_json_mode: true,
            supports_tool_calling: true,
            supports_kv_cache_reuse: true,
        }
    }

    async fn loaded_model(&self) -> Option<ModelId> {
        self.active.read().await.as_ref().map(|w| w.model_id)
    }

    async fn load_model(&self, model: &ModelMetadata) -> Result<()> {
        if !self.binary_path.is_file() {
            return Err(PithError::new(
                ErrorCode::ModelLoadFailed,
                format!(
                    "llama.cpp worker binary not found at '{}'",
                    self.binary_path.display()
                ),
            )
            .with_hint(
                "install llama.cpp's llama-server binary and ensure it is on PATH (or configure runtime.llama_server_path)",
            ));
        }
        if !model.file_path.is_file() {
            return Err(PithError::new(
                ErrorCode::ModelNotFound,
                format!("GGUF file not found: '{}'", model.file_path.display()),
            ));
        }

        // Unload any previously active model first (conservative single-model strategy).
        self.unload_model().await?;

        let port = Self::pick_loopback_port()?;
        let mut cmd = tokio::process::Command::new(&self.binary_path);
        cmd.arg("--model")
            .arg(&model.file_path)
            // Strict loopback-only binding so the worker can never be reached remotely.
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("--ctx-size")
            .arg(self.context_size.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(t) = self.threads {
            cmd.arg("--threads").arg(t.to_string());
        }

        let mut child = cmd.spawn().map_err(|e| {
            PithError::new(
                ErrorCode::ModelLoadFailed,
                format!("failed to start llama-server: {e}"),
            )
        })?;

        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "llama_server", "{line}");
                }
            });
        }

        let health_url = format!("http://127.0.0.1:{port}/health");
        let mut ready = false;
        for _ in 0..120 {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(PithError::new(
                    ErrorCode::ModelLoadFailed,
                    format!("llama-server exited prematurely with status {status}"),
                ));
            }
            if let Ok(resp) = self.client.get(&health_url).send().await {
                if resp.status().is_success() {
                    ready = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        if !ready {
            let _ = child.kill().await;
            return Err(PithError::new(
                ErrorCode::RequestTimeout,
                "timed out waiting for llama-server loopback worker to become ready",
            ));
        }

        info!(model = %model.name, port, "Loaded GGUF model via llama-server (loopback only)");
        let mut guard = self.active.write().await;
        *guard = Some(ActiveWorker {
            model_id: model.id,
            port,
            child,
        });
        Ok(())
    }

    async fn unload_model(&self) -> Result<()> {
        let prev = self.active.write().await.take();
        if let Some(mut worker) = prev {
            info!(model_id = %worker.model_id, "Unloading llama-server worker");
            if let Err(e) = worker.child.kill().await {
                warn!("error stopping llama-server worker: {e}");
            }
        }
        Ok(())
    }

    async fn generate(
        &self,
        request: GenerationRequest,
        cancel: CancellationToken,
        sink: &mut dyn TokenSink,
    ) -> Result<()> {
        let port = {
            let guard = self.active.read().await;
            let worker = guard.as_ref().ok_or_else(|| {
                PithError::new(ErrorCode::ModelNotFound, "no model is currently loaded")
                    .with_hint("load a local GGUF model before calling /v1/chat/completions")
            })?;
            if worker.model_id != request.model_id {
                return Err(PithError::new(
                    ErrorCode::ModelNotFound,
                    format!("requested model '{}' is not loaded", request.model_id),
                )
                .with_hint("load the requested model first"));
            }
            worker.port
        };

        let mut payload = serde_json::json!({
            "messages": request.messages,
            "stream": true,
            "cache_prompt": true,
            "max_tokens": request.max_tokens,
        });
        if let Some(temp) = request.temperature {
            payload["temperature"] = serde_json::json!(temp);
        }
        if let Some(top_p) = request.top_p {
            payload["top_p"] = serde_json::json!(top_p);
        }
        if !request.stop_sequences.is_empty() {
            payload["stop"] = serde_json::json!(request.stop_sequences);
        }
        if request.json_mode {
            payload["response_format"] = serde_json::json!({ "type": "json_object" });
        }
        if let Some(tools) = request.tools {
            payload["tools"] = serde_json::json!(tools);
        }
        if let Some(choice) = request.tool_choice {
            payload["tool_choice"] = choice;
        }

        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
        let resp = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(PithError::new(ErrorCode::Cancelled, "generation cancelled"));
            }
            res = self.client.post(&url).json(&payload).send() => {
                res.map_err(|e| PithError::new(ErrorCode::InferenceFailed, format!("worker request failed: {e}")))?
            }
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(PithError::new(
                ErrorCode::InferenceFailed,
                format!("llama-server returned HTTP {status}: {body}"),
            ));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        loop {
            let next_chunk = tokio::select! {
                _ = cancel.cancelled() => {
                    return Err(PithError::new(ErrorCode::Cancelled, "client disconnected; generation cancelled"));
                }
                chunk = stream.next() => chunk,
            };

            let Some(chunk_res) = next_chunk else {
                break;
            };
            let bytes = chunk_res.map_err(|e| {
                PithError::new(
                    ErrorCode::InferenceFailed,
                    format!("error reading inference stream: {e}"),
                )
            })?;
            buf.push_str(&String::from_utf8_lossy(&bytes));

            while let Some(newline_pos) = buf.find('\n') {
                let line = buf[..newline_pos].trim().to_string();
                buf.drain(..=newline_pos);

                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data == "[DONE]" {
                    sink.on_token(TokenDelta {
                        text: String::new(),
                        tool_calls: None,
                        is_final: true,
                        finish_reason: Some("stop".to_string()),
                        prompt_tokens: None,
                        completion_tokens: None,
                    })?;
                    return Ok(());
                }
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
                    let choice = json
                        .get("choices")
                        .and_then(|c| c.as_array())
                        .and_then(|a| a.first());
                    let text = choice
                        .and_then(|c| c.get("delta"))
                        .and_then(|d| d.get("content"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let tool_calls = choice
                        .and_then(|c| c.get("delta"))
                        .and_then(|d| d.get("tool_calls"))
                        .and_then(|v| v.as_array())
                        .cloned();
                    let finish_reason = choice
                        .and_then(|c| c.get("finish_reason"))
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    let usage = json.get("usage");
                    let prompt_tokens = usage
                        .and_then(|u| u.get("prompt_tokens"))
                        .and_then(|v| v.as_u64())
                        .and_then(|v| u32::try_from(v).ok());
                    let completion_tokens = usage
                        .and_then(|u| u.get("completion_tokens"))
                        .and_then(|v| v.as_u64())
                        .and_then(|v| u32::try_from(v).ok());

                    if !text.is_empty() || tool_calls.is_some() || finish_reason.is_some() {
                        sink.on_token(TokenDelta {
                            text,
                            tool_calls,
                            is_final: finish_reason.is_some(),
                            finish_reason,
                            prompt_tokens,
                            completion_tokens,
                        })?;
                    }
                }
            }
        }

        Ok(())
    }
}

/// Strictly test-only deterministic engine for fast CI SSE/cancellation/OpenCode contract tests.
///
/// Never compiled or wired into production binaries.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct TestOnlyEngine {
    loaded: Arc<RwLock<Option<ModelId>>>,
}

#[cfg(any(test, feature = "test-support"))]
impl TestOnlyEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(any(test, feature = "test-support"))]
#[async_trait]
impl InferenceEngine for TestOnlyEngine {
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            backend: AccelerationBackend::Cpu,
            backend_name: "test-only-adapter".to_string(),
            supports_streaming: true,
            supports_json_mode: true,
            supports_tool_calling: true,
            supports_kv_cache_reuse: false,
        }
    }

    async fn loaded_model(&self) -> Option<ModelId> {
        *self.loaded.read().await
    }

    async fn load_model(&self, model: &ModelMetadata) -> Result<()> {
        *self.loaded.write().await = Some(model.id);
        Ok(())
    }

    async fn unload_model(&self) -> Result<()> {
        *self.loaded.write().await = None;
        Ok(())
    }

    async fn generate(
        &self,
        request: GenerationRequest,
        cancel: CancellationToken,
        sink: &mut dyn TokenSink,
    ) -> Result<()> {
        let chunks = ["Hello", " from", " Pith", " test", " engine."];
        for (idx, chunk) in chunks.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(PithError::new(
                    ErrorCode::Cancelled,
                    "cancelled during test generation",
                ));
            }
            sink.on_token(TokenDelta {
                text: (*chunk).to_string(),
                tool_calls: None,
                is_final: idx + 1 == chunks.len(),
                finish_reason: if idx + 1 == chunks.len() {
                    Some("stop".to_string())
                } else {
                    None
                },
                prompt_tokens: Some(8),
                completion_tokens: Some(chunks.len() as u32),
            })?;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let _ = request.rendered_prompt;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_renderer_produces_chatml_and_estimate() {
        let msgs = vec![
            ChatMessage {
                role: "system".to_string(),
                content: Some("You are Pith.".to_string()),
                tool_calls: None,
                tool_call_id: None,
            },
            ChatMessage {
                role: "user".to_string(),
                content: Some("Say hi".to_string()),
                tool_calls: None,
                tool_call_id: None,
            },
        ];
        let (rendered, est) = render_chat_prompt(&msgs, None);
        assert!(rendered.contains("<|im_start|>system"));
        assert!(rendered.contains("Say hi"));
        assert!(rendered.ends_with("<|im_start|>assistant\n"));
        assert!(est > 0);
    }

    #[tokio::test]
    async fn llama_engine_reports_missing_binary_honestly() {
        let engine = LlamaServerEngine::new(PathBuf::from("/nonexistent/llama-server"), 2048, None);
        let model = ModelMetadata {
            id: ModelId::new(),
            name: "test".to_string(),
            file_path: PathBuf::from("/nonexistent/model.gguf"),
            sha256: None,
            size_bytes: 0,
            architecture: None,
            quantization: None,
            context_length: None,
            chat_template: None,
        };
        let err = engine
            .load_model(&model)
            .await
            .expect_err("must fail honestly");
        assert_eq!(err.code, ErrorCode::ModelLoadFailed);
        assert!(err.recovery_hint.is_some());
    }
}
