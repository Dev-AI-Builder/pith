use serde::{Deserialize, Serialize};
use sqlx::FromRow;

use pith_common::Result;

use crate::db::{map_sqlx_err, Database};

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq, Eq)]
pub struct ModelRecord {
    pub id: String,
    pub name: String,
    pub file_path: String,
    pub sha256: Option<String>,
    pub size_bytes: i64,
    pub architecture: Option<String>,
    pub quantization: Option<String>,
    pub context_length: Option<i64>,
    pub chat_template: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq)]
pub struct ModelPresetRecord {
    pub id: String,
    pub model_id: String,
    pub name: String,
    pub system_prompt: Option<String>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub max_tokens: Option<i64>,
    pub stop_sequences_json: String,
    pub context_length: Option<i64>,
    pub kv_cache_quant: Option<String>,
    pub gpu_layers: Option<i64>,
    pub is_default: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq, Eq)]
pub struct ApiKeyRecord {
    pub id: String,
    pub name: String,
    pub key_prefix: String,
    pub key_hash: String,
    pub hash_algorithm: String,
    pub scopes_json: String,
    pub model_allowlist_json: Option<String>,
    pub rpm_limit: Option<i64>,
    pub tpm_limit: Option<i64>,
    pub expires_at: Option<String>,
    pub revoked_at: Option<String>,
    pub last_used_at: Option<String>,
    pub total_requests: i64,
    pub total_tokens: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq, Eq)]
pub struct SettingRecord {
    pub key: String,
    pub value_json: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq, Eq)]
pub struct ServerSessionRecord {
    pub id: String,
    pub bind_addr: String,
    pub port: i64,
    pub lan_enabled: i64,
    pub started_at: String,
    pub stopped_at: Option<String>,
    pub uptime_ms: Option<i64>,
    pub total_requests: i64,
    pub failed_requests: i64,
    pub peak_queue_depth: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq, Eq)]
pub struct RequestMetricRecord {
    pub id: String,
    pub session_id: Option<String>,
    pub api_key_id: Option<String>,
    pub model_id: Option<String>,
    pub endpoint: String,
    pub status: String,
    pub http_status: i64,
    pub error_code: Option<String>,
    pub ttft_ms: Option<i64>,
    pub duration_ms: i64,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub client_is_lan: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct RequestSummary {
    pub total_requests: i64,
    pub failed_requests: i64,
    pub cancelled_requests: i64,
    pub total_prompt_tokens: i64,
    pub total_completion_tokens: i64,
}

impl Database {
    pub async fn insert_model(&self, model: &ModelRecord) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO models (
                id, name, file_path, sha256, size_bytes, architecture,
                quantization, context_length, chat_template, status, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&model.id)
        .bind(&model.name)
        .bind(&model.file_path)
        .bind(&model.sha256)
        .bind(model.size_bytes)
        .bind(&model.architecture)
        .bind(&model.quantization)
        .bind(model.context_length)
        .bind(&model.chat_template)
        .bind(&model.status)
        .bind(&model.created_at)
        .bind(&model.updated_at)
        .execute(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to insert model", e))?;
        Ok(())
    }

    pub async fn list_models(&self) -> Result<Vec<ModelRecord>> {
        sqlx::query_as::<_, ModelRecord>("SELECT * FROM models ORDER BY created_at DESC")
            .fetch_all(self.pool())
            .await
            .map_err(|e| map_sqlx_err("failed to list models", e))
    }

    pub async fn delete_model(&self, id: &str) -> Result<u64> {
        let res = sqlx::query("DELETE FROM models WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(|e| map_sqlx_err("failed to delete model", e))?;
        Ok(res.rows_affected())
    }

    pub async fn insert_model_preset(&self, preset: &ModelPresetRecord) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO model_presets (
                id, model_id, name, system_prompt, temperature, top_p, max_tokens,
                stop_sequences_json, context_length, kv_cache_quant, gpu_layers,
                is_default, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&preset.id)
        .bind(&preset.model_id)
        .bind(&preset.name)
        .bind(&preset.system_prompt)
        .bind(preset.temperature)
        .bind(preset.top_p)
        .bind(preset.max_tokens)
        .bind(&preset.stop_sequences_json)
        .bind(preset.context_length)
        .bind(&preset.kv_cache_quant)
        .bind(preset.gpu_layers)
        .bind(preset.is_default)
        .bind(&preset.created_at)
        .bind(&preset.updated_at)
        .execute(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to insert model preset", e))?;
        Ok(())
    }

    pub async fn list_presets_for_model(&self, model_id: &str) -> Result<Vec<ModelPresetRecord>> {
        sqlx::query_as::<_, ModelPresetRecord>(
            "SELECT * FROM model_presets WHERE model_id = ? ORDER BY is_default DESC, name ASC",
        )
        .bind(model_id)
        .fetch_all(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to list model presets", e))
    }

    pub async fn insert_api_key(&self, key: &ApiKeyRecord) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO api_keys (
                id, name, key_prefix, key_hash, hash_algorithm, scopes_json,
                model_allowlist_json, rpm_limit, tpm_limit, expires_at, revoked_at,
                last_used_at, total_requests, total_tokens, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&key.id)
        .bind(&key.name)
        .bind(&key.key_prefix)
        .bind(&key.key_hash)
        .bind(&key.hash_algorithm)
        .bind(&key.scopes_json)
        .bind(&key.model_allowlist_json)
        .bind(key.rpm_limit)
        .bind(key.tpm_limit)
        .bind(&key.expires_at)
        .bind(&key.revoked_at)
        .bind(&key.last_used_at)
        .bind(key.total_requests)
        .bind(key.total_tokens)
        .bind(&key.created_at)
        .bind(&key.updated_at)
        .execute(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to insert api key", e))?;
        Ok(())
    }

    pub async fn upsert_setting(&self, setting: &SettingRecord) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO settings (key, value_json, updated_at)
               VALUES (?, ?, ?)
               ON CONFLICT(key) DO UPDATE SET
                 value_json = excluded.value_json,
                 updated_at = excluded.updated_at"#,
        )
        .bind(&setting.key)
        .bind(&setting.value_json)
        .bind(&setting.updated_at)
        .execute(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to upsert setting", e))?;
        Ok(())
    }

    pub async fn get_setting(&self, key: &str) -> Result<Option<SettingRecord>> {
        sqlx::query_as::<_, SettingRecord>("SELECT * FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(self.pool())
            .await
            .map_err(|e| map_sqlx_err("failed to get setting", e))
    }

    pub async fn insert_session(&self, session: &ServerSessionRecord) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO server_sessions (
                id, bind_addr, port, lan_enabled, started_at, stopped_at,
                uptime_ms, total_requests, failed_requests, peak_queue_depth
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&session.id)
        .bind(&session.bind_addr)
        .bind(session.port)
        .bind(session.lan_enabled)
        .bind(&session.started_at)
        .bind(&session.stopped_at)
        .bind(session.uptime_ms)
        .bind(session.total_requests)
        .bind(session.failed_requests)
        .bind(session.peak_queue_depth)
        .execute(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to insert server session", e))?;
        Ok(())
    }

    pub async fn insert_request_metric(&self, metric: &RequestMetricRecord) -> Result<()> {
        sqlx::query(
            r#"INSERT INTO requests (
                id, session_id, api_key_id, model_id, endpoint, status,
                http_status, error_code, ttft_ms, duration_ms, prompt_tokens,
                completion_tokens, client_is_lan, created_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&metric.id)
        .bind(&metric.session_id)
        .bind(&metric.api_key_id)
        .bind(&metric.model_id)
        .bind(&metric.endpoint)
        .bind(&metric.status)
        .bind(metric.http_status)
        .bind(&metric.error_code)
        .bind(metric.ttft_ms)
        .bind(metric.duration_ms)
        .bind(metric.prompt_tokens)
        .bind(metric.completion_tokens)
        .bind(metric.client_is_lan)
        .bind(&metric.created_at)
        .execute(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to insert request metric", e))?;
        Ok(())
    }

    pub async fn summarize_requests(&self) -> Result<RequestSummary> {
        let row: (i64, i64, i64, i64, i64) = sqlx::query_as(
            r#"SELECT
                COUNT(*),
                COALESCE(SUM(CASE WHEN status = 'error' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'cancelled' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(COALESCE(prompt_tokens, 0)), 0),
                COALESCE(SUM(COALESCE(completion_tokens, 0)), 0)
               FROM requests"#,
        )
        .fetch_one(self.pool())
        .await
        .map_err(|e| map_sqlx_err("failed to summarize requests", e))?;

        Ok(RequestSummary {
            total_requests: row.0,
            failed_requests: row.1,
            cancelled_requests: row.2,
            total_prompt_tokens: row.3,
            total_completion_tokens: row.4,
        })
    }

    /// One-click local history clearing for privacy settings.
    pub async fn clear_request_history(&self) -> Result<u64> {
        let res = sqlx::query("DELETE FROM requests")
            .execute(self.pool())
            .await
            .map_err(|e| map_sqlx_err("failed to clear request history", e))?;
        Ok(res.rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn now_rfc3339() -> String {
        chrono::Utc::now().to_rfc3339()
    }

    #[tokio::test]
    async fn migrations_create_all_required_tables_and_are_idempotent() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("nested").join("pith.sqlite");
        let db = Database::open(&db_path).await.expect("open db");
        // Re-running migrations must succeed cleanly.
        db.migrate().await.expect("idempotent migrate");

        let tables = db.list_tables().await.expect("list tables");
        for expected in [
            "api_keys",
            "model_presets",
            "models",
            "requests",
            "server_sessions",
            "settings",
        ] {
            assert!(tables.contains(&expected.to_string()), "missing {expected}");
        }

        // Verify prompt/response bodies are NOT stored in `requests`.
        let req_cols = db.list_columns("requests").await.expect("requests cols");
        assert!(!req_cols.iter().any(|c| c.contains("prompt_body")));
        assert!(!req_cols.iter().any(|c| c.contains("response_body")));
        assert!(!req_cols.iter().any(|c| c == "messages"));

        db.close().await;
    }

    #[tokio::test]
    async fn foreign_keys_cascade_and_constraints_hold() {
        let db = Database::open_in_memory().await.expect("in-memory db");
        let now = now_rfc3339();

        let model = ModelRecord {
            id: "m1".to_string(),
            name: "test-model".to_string(),
            file_path: "/models/test.gguf".to_string(),
            sha256: None,
            size_bytes: 1024,
            architecture: Some("llama".to_string()),
            quantization: Some("Q4_K_M".to_string()),
            context_length: Some(4096),
            chat_template: None,
            status: "ready".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        db.insert_model(&model).await.expect("insert model");

        let preset = ModelPresetRecord {
            id: "p1".to_string(),
            model_id: "m1".to_string(),
            name: "coding".to_string(),
            system_prompt: Some("You are a concise coding assistant.".to_string()),
            temperature: Some(0.2),
            top_p: Some(0.95),
            max_tokens: Some(1024),
            stop_sequences_json: "[]".to_string(),
            context_length: Some(4096),
            kv_cache_quant: Some("q8_0".to_string()),
            gpu_layers: Some(0),
            is_default: 1,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        db.insert_model_preset(&preset)
            .await
            .expect("insert preset");

        // Deleting a model cascades to its presets.
        assert_eq!(db.delete_model("m1").await.expect("delete model"), 1);
        assert!(db
            .list_presets_for_model("m1")
            .await
            .expect("list presets")
            .is_empty());

        // Inserting a preset for a missing model must fail FK check.
        let bad_preset = ModelPresetRecord {
            id: "p2".to_string(),
            model_id: "does-not-exist".to_string(),
            ..preset
        };
        assert!(db.insert_model_preset(&bad_preset).await.is_err());
    }

    #[tokio::test]
    async fn settings_upsert_request_metrics_and_clear_history_work() {
        let db = Database::open_in_memory().await.expect("in-memory db");
        let now = now_rfc3339();

        db.upsert_setting(&SettingRecord {
            key: "theme".to_string(),
            value_json: "\"dark\"".to_string(),
            updated_at: now.clone(),
        })
        .await
        .expect("insert setting");
        db.upsert_setting(&SettingRecord {
            key: "theme".to_string(),
            value_json: "\"light\"".to_string(),
            updated_at: now.clone(),
        })
        .await
        .expect("update setting");

        let setting = db.get_setting("theme").await.expect("get").expect("exists");
        assert_eq!(setting.value_json, "\"light\"");

        db.insert_api_key(&ApiKeyRecord {
            id: "k1".to_string(),
            name: "opencode".to_string(),
            key_prefix: "pith_live_abcd".to_string(),
            key_hash: "deadbeef_hash_verifier".to_string(),
            hash_algorithm: "argon2id".to_string(),
            scopes_json: "[\"inference\",\"models:read\"]".to_string(),
            model_allowlist_json: None,
            rpm_limit: Some(60),
            tpm_limit: None,
            expires_at: None,
            revoked_at: None,
            last_used_at: None,
            total_requests: 0,
            total_tokens: 0,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .await
        .expect("insert key");

        db.insert_session(&ServerSessionRecord {
            id: "s1".to_string(),
            bind_addr: "127.0.0.1".to_string(),
            port: 1234,
            lan_enabled: 0,
            started_at: now.clone(),
            stopped_at: None,
            uptime_ms: None,
            total_requests: 0,
            failed_requests: 0,
            peak_queue_depth: 0,
        })
        .await
        .expect("insert session");

        db.insert_request_metric(&RequestMetricRecord {
            id: "r1".to_string(),
            session_id: Some("s1".to_string()),
            api_key_id: Some("k1".to_string()),
            model_id: None,
            endpoint: "/v1/chat/completions".to_string(),
            status: "ok".to_string(),
            http_status: 200,
            error_code: None,
            ttft_ms: Some(120),
            duration_ms: 840,
            prompt_tokens: Some(100),
            completion_tokens: Some(50),
            client_is_lan: 0,
            created_at: now.clone(),
        })
        .await
        .expect("insert ok metric");

        db.insert_request_metric(&RequestMetricRecord {
            id: "r2".to_string(),
            session_id: Some("s1".to_string()),
            api_key_id: None,
            model_id: None,
            endpoint: "/v1/chat/completions".to_string(),
            status: "error".to_string(),
            http_status: 403,
            error_code: Some("public_network_forbidden".to_string()),
            ttft_ms: None,
            duration_ms: 2,
            prompt_tokens: None,
            completion_tokens: None,
            client_is_lan: 0,
            created_at: now,
        })
        .await
        .expect("insert err metric");

        let summary = db.summarize_requests().await.expect("summary");
        assert_eq!(summary.total_requests, 2);
        assert_eq!(summary.failed_requests, 1);
        assert_eq!(summary.total_prompt_tokens, 100);
        assert_eq!(summary.total_completion_tokens, 50);

        let cleared = db.clear_request_history().await.expect("clear");
        assert_eq!(cleared, 2);
        assert_eq!(
            db.summarize_requests()
                .await
                .expect("after clear")
                .total_requests,
            0
        );
    }
}
