use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use pith_common::{
    now_rfc3339, utc_now, ApiKeyId, ErrorCode, KeyScope, ModelId, PithError, Redacted, Result,
};
use pith_storage::{ApiKeyRecord, Database};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use tokio::sync::Mutex;

pub use pith_common::API_KEY_PREFIX;

const HASH_ALGO: &str = "sha256-256bit-csprng";

/// Verified identity and policy attached to an authenticated API key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthenticatedPrincipal {
    pub key_id: ApiKeyId,
    pub scopes: Vec<KeyScope>,
    pub model_allowlist: Option<Vec<ModelId>>,
    pub rpm_limit: Option<u32>,
    pub tpm_limit: Option<u32>,
}

impl AuthenticatedPrincipal {
    pub fn has_scope(&self, required: KeyScope) -> bool {
        self.scopes.contains(&KeyScope::Admin) || self.scopes.contains(&required)
    }

    pub fn can_access_model(&self, model_id: &ModelId) -> bool {
        match &self.model_allowlist {
            None => true,
            Some(list) => list.contains(model_id),
        }
    }
}

/// Parameters for creating a new API key.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateApiKeyRequest {
    pub name: String,
    pub scopes: Vec<KeyScope>,
    #[serde(default)]
    pub model_allowlist: Option<Vec<ModelId>>,
    #[serde(default)]
    pub rpm_limit: Option<u32>,
    #[serde(default)]
    pub tpm_limit: Option<u32>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
}

/// Response returned ONCE at key creation containing the plaintext secret.
#[derive(Debug, Clone)]
pub struct CreatedApiKey {
    pub record: ApiKeyRecord,
    pub plaintext_key: Redacted<String>,
}

/// Backend API-key verification contract.
#[async_trait]
pub trait KeyVerifier: Send + Sync {
    async fn verify(&self, raw_key: &Redacted<String>) -> Result<AuthenticatedPrincipal>;
}

/// Generates a 256-bit CSPRNG `pith_live_` key and its hex SHA-256 verifier.
pub fn generate_api_key() -> (Redacted<String>, String, String) {
    let mut entropy = [0u8; 32];
    OsRng.fill_bytes(&mut entropy);
    let token_hex = hex::encode(entropy);
    let full = format!("{API_KEY_PREFIX}{token_hex}");
    let prefix = format!("{API_KEY_PREFIX}{}", &token_hex[..8]);
    let hash = hash_api_key(&full);
    (Redacted::new(full), prefix, hash)
}

pub fn hash_api_key(raw_key: &str) -> String {
    let digest = Sha256::digest(raw_key.as_bytes());
    hex::encode(digest)
}

fn verify_hash_constant_time(expected_hex: &str, raw_key: &str) -> bool {
    let actual_hex = hash_api_key(raw_key);
    if expected_hex.len() != actual_hex.len() {
        return false;
    }
    expected_hex.as_bytes().ct_eq(actual_hex.as_bytes()).into()
}

/// SQLite-backed API key manager with sliding-window RPM/TPM rate limiting.
#[derive(Debug, Clone)]
pub struct AuthService {
    db: Database,
    limiter: Arc<Mutex<RateLimiterState>>,
}

#[derive(Debug, Default)]
struct RateLimiterState {
    requests: HashMap<String, VecDeque<Instant>>,
    tokens: HashMap<String, VecDeque<(Instant, u32)>>,
}

impl AuthService {
    pub fn new(db: Database) -> Self {
        Self {
            db,
            limiter: Arc::new(Mutex::new(RateLimiterState::default())),
        }
    }

    pub async fn create_key(&self, req: CreateApiKeyRequest) -> Result<CreatedApiKey> {
        let name = req.name.trim().to_string();
        if name.is_empty() {
            return Err(PithError::new(
                ErrorCode::InvalidRequest,
                "API key name cannot be empty",
            ));
        }
        if req.scopes.is_empty() {
            return Err(PithError::new(
                ErrorCode::InvalidRequest,
                "API key must have at least one scope",
            ));
        }

        let (plaintext_key, prefix, key_hash) = generate_api_key();
        let now = now_rfc3339();
        let scopes_json = serde_json::to_string(&req.scopes)
            .map_err(|e| PithError::new(ErrorCode::InternalError, e.to_string()))?;
        let model_allowlist_json = match req.model_allowlist {
            Some(list) => Some(
                serde_json::to_string(&list)
                    .map_err(|e| PithError::new(ErrorCode::InternalError, e.to_string()))?,
            ),
            None => None,
        };

        let record = ApiKeyRecord {
            id: ApiKeyId::new().to_string(),
            name,
            key_prefix: prefix,
            key_hash,
            hash_algorithm: HASH_ALGO.to_string(),
            scopes_json,
            model_allowlist_json,
            rpm_limit: req.rpm_limit.map(i64::from),
            tpm_limit: req.tpm_limit.map(i64::from),
            expires_at: req.expires_at.and_then(|d| d.format(&Rfc3339).ok()),
            revoked_at: None,
            last_used_at: None,
            total_requests: 0,
            total_tokens: 0,
            created_at: now.clone(),
            updated_at: now,
        };

        self.db.insert_api_key(&record).await?;
        Ok(CreatedApiKey {
            record,
            plaintext_key,
        })
    }

    pub async fn list_keys(&self) -> Result<Vec<ApiKeyRecord>> {
        sqlx::query_as::<_, ApiKeyRecord>("SELECT * FROM api_keys ORDER BY created_at DESC")
            .fetch_all(self.db.pool())
            .await
            .map_err(|e| PithError::new(ErrorCode::StorageError, format!("list keys failed: {e}")))
    }

    pub async fn rename_key(&self, id: &str, new_name: &str) -> Result<bool> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(PithError::new(
                ErrorCode::InvalidRequest,
                "API key name cannot be empty",
            ));
        }
        let res = sqlx::query("UPDATE api_keys SET name = ?, updated_at = ? WHERE id = ?")
            .bind(trimmed)
            .bind(now_rfc3339())
            .bind(id)
            .execute(self.db.pool())
            .await
            .map_err(|e| PithError::new(ErrorCode::StorageError, format!("rename failed: {e}")))?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn revoke_key(&self, id: &str) -> Result<bool> {
        let now = now_rfc3339();
        let res = sqlx::query(
            "UPDATE api_keys SET revoked_at = ?, updated_at = ? WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(&now)
        .bind(&now)
        .bind(id)
        .execute(self.db.pool())
        .await
        .map_err(|e| PithError::new(ErrorCode::StorageError, format!("revoke failed: {e}")))?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn record_usage(&self, key_id: &str, tokens: u64) -> Result<()> {
        let now = now_rfc3339();
        sqlx::query(
            "UPDATE api_keys SET last_used_at = ?, total_requests = total_requests + 1, total_tokens = total_tokens + ?, updated_at = ? WHERE id = ?",
        )
        .bind(&now)
        .bind(i64::try_from(tokens).unwrap_or(0))
        .bind(&now)
        .bind(key_id)
        .execute(self.db.pool())
        .await
        .map_err(|e| PithError::new(ErrorCode::StorageError, format!("usage update failed: {e}")))?;
        Ok(())
    }

    /// Checks and consumes sliding-window 60-second RPM/TPM quota for a principal.
    pub async fn check_rate_limit(
        &self,
        principal: &AuthenticatedPrincipal,
        estimated_tokens: u32,
    ) -> Result<()> {
        let window = Duration::from_secs(60);
        let now = Instant::now();
        let key_str = principal.key_id.to_string();
        let mut state = self.limiter.lock().await;

        if let Some(rpm) = principal.rpm_limit {
            let entry = state.requests.entry(key_str.clone()).or_default();
            while let Some(front) = entry.front() {
                if now.duration_since(*front) > window {
                    entry.pop_front();
                } else {
                    break;
                }
            }
            if entry.len() >= rpm as usize {
                return Err(PithError::new(
                    ErrorCode::RateLimited,
                    format!("API key exceeded RPM limit ({rpm}/min)"),
                )
                .with_hint("retry after a short delay or raise rpm_limit on this key"));
            }
            entry.push_back(now);
        }

        if let Some(tpm) = principal.tpm_limit {
            let entry = state.tokens.entry(key_str).or_default();
            while let Some((ts, _)) = entry.front() {
                if now.duration_since(*ts) > window {
                    entry.pop_front();
                } else {
                    break;
                }
            }
            let used: u32 = entry.iter().map(|(_, t)| *t).sum();
            if used.saturating_add(estimated_tokens) > tpm {
                return Err(PithError::new(
                    ErrorCode::RateLimited,
                    format!("API key exceeded TPM limit ({tpm}/min)"),
                )
                .with_hint("wait for the 60s token window to reset or raise tpm_limit"));
            }
            entry.push_back((now, estimated_tokens));
        }

        Ok(())
    }
}

#[async_trait]
impl KeyVerifier for AuthService {
    async fn verify(&self, raw_key: &Redacted<String>) -> Result<AuthenticatedPrincipal> {
        let raw = raw_key.expose();
        if !raw.starts_with(API_KEY_PREFIX) {
            return Err(PithError::new(
                ErrorCode::Unauthorized,
                "invalid API key format",
            ));
        }

        let hash = hash_api_key(raw);
        let record = sqlx::query_as::<_, ApiKeyRecord>("SELECT * FROM api_keys WHERE key_hash = ?")
            .bind(&hash)
            .fetch_optional(self.db.pool())
            .await
            .map_err(|e| {
                PithError::new(ErrorCode::StorageError, format!("key lookup failed: {e}"))
            })?
            .ok_or_else(|| PithError::new(ErrorCode::Unauthorized, "invalid API key"))?;

        if !verify_hash_constant_time(&record.key_hash, raw) {
            return Err(PithError::new(ErrorCode::Unauthorized, "invalid API key"));
        }

        if record.revoked_at.is_some() {
            return Err(PithError::new(
                ErrorCode::Unauthorized,
                "API key has been revoked",
            ));
        }

        if let Some(exp) = &record.expires_at {
            if let Ok(parsed) = OffsetDateTime::parse(exp, &Rfc3339) {
                if utc_now() > parsed {
                    return Err(PithError::new(
                        ErrorCode::Unauthorized,
                        "API key has expired",
                    ));
                }
            }
        }

        let key_uuid = record
            .id
            .parse()
            .map_err(|_| PithError::new(ErrorCode::StorageError, "corrupt key id"))?;
        let scopes: Vec<KeyScope> = serde_json::from_str(&record.scopes_json)
            .map_err(|_| PithError::new(ErrorCode::StorageError, "corrupt key scopes"))?;
        let model_allowlist: Option<Vec<ModelId>> = match record.model_allowlist_json {
            Some(ref s) => Some(
                serde_json::from_str(s)
                    .map_err(|_| PithError::new(ErrorCode::StorageError, "corrupt allowlist"))?,
            ),
            None => None,
        };

        Ok(AuthenticatedPrincipal {
            key_id: ApiKeyId::from_uuid(key_uuid),
            scopes,
            model_allowlist,
            rpm_limit: record.rpm_limit.and_then(|v| u32::try_from(v).ok()),
            tpm_limit: record.tpm_limit.and_then(|v| u32::try_from(v).ok()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_and_allowlist_checks_work() {
        let m1 = ModelId::new();
        let m2 = ModelId::new();
        let principal = AuthenticatedPrincipal {
            key_id: ApiKeyId::new(),
            scopes: vec![KeyScope::Inference],
            model_allowlist: Some(vec![m1]),
            rpm_limit: Some(60),
            tpm_limit: None,
        };

        assert!(principal.has_scope(KeyScope::Inference));
        assert!(!principal.has_scope(KeyScope::Admin));
        assert!(principal.can_access_model(&m1));
        assert!(!principal.can_access_model(&m2));
    }

    #[tokio::test]
    async fn create_verify_revoke_and_rate_limit_work() {
        let db = Database::open_in_memory().await.expect("db");
        let auth = AuthService::new(db);

        let created = auth
            .create_key(CreateApiKeyRequest {
                name: "opencode".to_string(),
                scopes: vec![KeyScope::Inference, KeyScope::ModelsRead],
                model_allowlist: None,
                rpm_limit: Some(2),
                tpm_limit: Some(100),
                expires_at: None,
            })
            .await
            .expect("create");

        assert!(created.plaintext_key.expose().starts_with(API_KEY_PREFIX));
        assert_ne!(created.record.key_hash, *created.plaintext_key.expose());

        let principal = auth.verify(&created.plaintext_key).await.expect("verify");
        assert!(principal.has_scope(KeyScope::Inference));

        // RPM limit = 2
        assert!(auth.check_rate_limit(&principal, 30).await.is_ok());
        assert!(auth.check_rate_limit(&principal, 30).await.is_ok());
        let err = auth
            .check_rate_limit(&principal, 10)
            .await
            .expect_err("rpm limit");
        assert_eq!(err.code, ErrorCode::RateLimited);

        // Revoke blocks further auth
        assert!(auth.revoke_key(&created.record.id).await.expect("revoke"));
        let rev_err = auth
            .verify(&created.plaintext_key)
            .await
            .expect_err("revoked");
        assert_eq!(rev_err.code, ErrorCode::Unauthorized);
    }

    #[tokio::test]
    async fn expired_key_is_rejected() {
        let db = Database::open_in_memory().await.expect("db");
        let auth = AuthService::new(db);
        let past = utc_now() - time::Duration::minutes(5);
        let created = auth
            .create_key(CreateApiKeyRequest {
                name: "expired".to_string(),
                scopes: vec![KeyScope::Inference],
                model_allowlist: None,
                rpm_limit: None,
                tpm_limit: None,
                expires_at: Some(past),
            })
            .await
            .expect("create");
        let err = auth
            .verify(&created.plaintext_key)
            .await
            .expect_err("expired");
        assert_eq!(err.code, ErrorCode::Unauthorized);
    }
}
