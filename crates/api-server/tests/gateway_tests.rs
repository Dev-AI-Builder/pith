#![allow(clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use pith_api_server::{build_router, ApiServerPlan, AppState};
use pith_auth::AuthService;
use pith_common::{AppConfig, ModelId, SessionId};
use pith_hardware::SystemHardwareProbe;
use pith_model_manager::ModelMetadata;
use pith_runtime::{InferenceEngine, TestOnlyEngine};
use pith_scheduler::{RequestScheduler, SchedulerConfig};
use pith_storage::{Database, ModelRecord};
use tokio::net::TcpListener;

async fn spawn_test_server() -> (String, AppState) {
    let db = Database::open_in_memory().await.expect("db");
    let model_id = ModelId::new();
    let now = Utc::now().to_rfc3339();
    db.insert_model(&ModelRecord {
        id: model_id.to_string(),
        name: "test-model".to_string(),
        file_path: "/tmp/test.gguf".to_string(),
        sha256: None,
        size_bytes: 1024,
        architecture: Some("llama".to_string()),
        quantization: Some("Q4_K_M".to_string()),
        context_length: Some(4096),
        chat_template: None,
        status: "ready".to_string(),
        created_at: now.clone(),
        updated_at: now.clone(),
    })
    .await
    .expect("insert model");

    let engine = Arc::new(TestOnlyEngine::new());
    engine
        .load_model(&ModelMetadata {
            id: model_id,
            name: "test-model".to_string(),
            file_path: "/tmp/test.gguf".into(),
            sha256: None,
            size_bytes: 1024,
            architecture: None,
            quantization: None,
            context_length: Some(4096),
            chat_template: None,
        })
        .await
        .expect("load test model");

    let mut cfg = AppConfig::default();
    cfg.server.openapi_enabled = true;
    let plan = ApiServerPlan::from_server_config(&cfg.server).expect("plan");

    let state = AppState {
        plan,
        auth: AuthService::new(db.clone()),
        db,
        engine,
        scheduler: RequestScheduler::new(SchedulerConfig {
            max_queue_depth: 4,
            request_timeout: Duration::from_secs(10),
        }),
        hardware: Arc::new(SystemHardwareProbe::new()),
        session_id: SessionId::new(),
        started_at: Instant::now(),
        started_at_rfc3339: now,
        models_dir: std::env::temp_dir(),
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let router = build_router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    (format!("http://{addr}"), state)
}

#[tokio::test]
async fn gateway_health_lan_guard_streaming_and_openapi() {
    let (base, _state) = spawn_test_server().await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");

    // 1. Minimal health check exposes no private data and asserts LAN-only header.
    let health = client
        .get(format!("{base}/health"))
        .send()
        .await
        .expect("health");
    assert_eq!(health.status(), 200);
    assert_eq!(
        health
            .headers()
            .get("x-pith-lan-only")
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );
    let body = health.json::<serde_json::Value>().await.expect("json");
    assert_eq!(body, serde_json::json!({ "status": "ok" }));

    // 2. Spoofed public X-Forwarded-For is blocked with 403 public_network_forbidden.
    let blocked = client
        .get(format!("{base}/v1/models"))
        .header("X-Forwarded-For", "8.8.8.8")
        .send()
        .await
        .expect("blocked req");
    assert_eq!(blocked.status(), 403);
    let blocked_json = blocked.json::<serde_json::Value>().await.expect("json");
    assert_eq!(
        blocked_json["error"]["code"].as_str(),
        Some("public_network_forbidden")
    );

    // 3. Cannot disable lan_only_enforced via admin API.
    let lock = client
        .put(format!("{base}/api/v1/settings/lan_only_enforced"))
        .json(&serde_json::json!({ "value": false }))
        .send()
        .await
        .expect("lock");
    assert_eq!(lock.status(), 403);

    // 4. OpenAPI advertises only implemented endpoints.
    let openapi = client
        .get(format!("{base}/openapi.json"))
        .send()
        .await
        .expect("openapi")
        .json::<serde_json::Value>()
        .await
        .expect("json");
    let paths = openapi["paths"].as_object().expect("paths object");
    assert!(paths.contains_key("/health"));
    assert!(paths.contains_key("/v1/models"));
    assert!(paths.contains_key("/v1/chat/completions"));
    assert!(paths.contains_key("/v1/completions"));
    assert!(!paths.contains_key("/v1/embeddings"));

    // 5. Unsupported parameter n=3 fails explicitly with 400.
    let bad = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&serde_json::json!({
            "model": "test-model",
            "n": 3,
            "messages": [{ "role": "user", "content": "hi" }]
        }))
        .send()
        .await
        .expect("bad param");
    assert_eq!(bad.status(), 400);
    let bad_json = bad.json::<serde_json::Value>().await.expect("json");
    assert_eq!(
        bad_json["error"]["code"].as_str(),
        Some("unsupported_parameter")
    );

    // 6. Non-streaming completion returns valid OpenAI shape.
    let non_stream = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&serde_json::json!({
            "model": "test-model",
            "stream": false,
            "messages": [{ "role": "user", "content": "hello" }]
        }))
        .send()
        .await
        .expect("non stream");
    assert_eq!(non_stream.status(), 200);
    let ns_json = non_stream.json::<serde_json::Value>().await.expect("json");
    assert_eq!(
        ns_json["choices"][0]["message"]["content"].as_str(),
        Some("Hello from Pith test engine.")
    );

    // 7. True SSE streaming emits incremental chunks and terminates with [DONE].
    let sse = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&serde_json::json!({
            "model": "test-model",
            "stream": true,
            "messages": [{ "role": "user", "content": "hello" }]
        }))
        .send()
        .await
        .expect("stream");
    assert_eq!(sse.status(), 200);
    let text = sse.text().await.expect("sse text");
    assert!(text.contains("data: "));
    assert!(text.contains("Hello"));
    assert!(text.contains("data: [DONE]"));

    // 8. Scoped API key create -> verify -> revoke roundtrip via admin API.
    let created = client
        .post(format!("{base}/api/v1/keys"))
        .json(&serde_json::json!({
            "name": "opencode",
            "scopes": ["models:read"],
            "rpm_limit": 30
        }))
        .send()
        .await
        .expect("create key")
        .json::<serde_json::Value>()
        .await
        .expect("json");
    let secret = created["secret_once"].as_str().expect("secret once");
    let key_id = created["id"].as_str().expect("id");

    // Scope models:read allows /v1/models
    let ok_models = client
        .get(format!("{base}/v1/models"))
        .bearer_auth(secret)
        .send()
        .await
        .expect("models ok");
    assert_eq!(ok_models.status(), 200);

    // Scope models:read forbids /v1/chat/completions
    let denied_chat = client
        .post(format!("{base}/v1/chat/completions"))
        .bearer_auth(secret)
        .json(&serde_json::json!({
            "model": "test-model",
            "messages": [{ "role": "user", "content": "hi" }]
        }))
        .send()
        .await
        .expect("chat denied");
    assert_eq!(denied_chat.status(), 403);

    // Revoke key -> 401
    let rev = client
        .post(format!("{base}/api/v1/keys/{key_id}/revoke"))
        .send()
        .await
        .expect("revoke");
    assert_eq!(rev.status(), 200);
    let after_rev = client
        .get(format!("{base}/v1/models"))
        .bearer_auth(secret)
        .send()
        .await
        .expect("after rev");
    assert_eq!(after_rev.status(), 401);
}
