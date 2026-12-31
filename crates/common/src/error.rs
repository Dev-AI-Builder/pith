use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::redaction::scrub_secrets;

pub type Result<T> = std::result::Result<T, PithError>;

/// Machine-readable error codes shared across core, API gateway, CLI, and UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidConfig,
    InvalidPort,
    InvalidRequest,
    UnsupportedParameter,
    PathTraversal,
    WildcardBindForbidden,
    PublicNetworkForbidden,
    AuthRequiredOnLan,
    Unauthorized,
    Forbidden,
    RateLimited,
    ModelNotFound,
    ModelLoadFailed,
    OutOfMemory,
    PortInUse,
    QueueFull,
    RequestTimeout,
    Cancelled,
    InferenceFailed,
    StorageError,
    InternalError,
}

impl ErrorCode {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::InvalidRequest | Self::UnsupportedParameter | Self::PathTraversal => 400,
            Self::Unauthorized => 401,
            Self::Forbidden | Self::PublicNetworkForbidden | Self::AuthRequiredOnLan => 403,
            Self::ModelNotFound => 404,
            Self::PortInUse => 409,
            Self::RateLimited => 429,
            Self::QueueFull => 503,
            Self::RequestTimeout => 504,
            Self::Cancelled => 499,
            Self::InvalidConfig
            | Self::InvalidPort
            | Self::WildcardBindForbidden
            | Self::ModelLoadFailed
            | Self::OutOfMemory
            | Self::InferenceFailed
            | Self::StorageError
            | Self::InternalError => 500,
        }
    }

    pub fn openai_error_type(&self) -> &'static str {
        match self {
            Self::InvalidRequest | Self::UnsupportedParameter | Self::PathTraversal => {
                "invalid_request_error"
            }
            Self::Unauthorized => "authentication_error",
            Self::Forbidden | Self::PublicNetworkForbidden | Self::AuthRequiredOnLan => {
                "permission_error"
            }
            Self::ModelNotFound => "not_found_error",
            Self::RateLimited => "rate_limit_error",
            Self::QueueFull | Self::OutOfMemory => "server_overloaded_error",
            _ => "server_error",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::InvalidPort => "invalid_port",
            Self::InvalidRequest => "invalid_request",
            Self::UnsupportedParameter => "unsupported_parameter",
            Self::PathTraversal => "path_traversal",
            Self::WildcardBindForbidden => "wildcard_bind_forbidden",
            Self::PublicNetworkForbidden => "public_network_forbidden",
            Self::AuthRequiredOnLan => "auth_required_on_lan",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::RateLimited => "rate_limited",
            Self::ModelNotFound => "model_not_found",
            Self::ModelLoadFailed => "model_load_failed",
            Self::OutOfMemory => "out_of_memory",
            Self::PortInUse => "port_in_use",
            Self::QueueFull => "queue_full",
            Self::RequestTimeout => "request_timeout",
            Self::Cancelled => "cancelled",
            Self::InferenceFailed => "inference_failed",
            Self::StorageError => "storage_error",
            Self::InternalError => "internal_error",
        }
    }
}

/// Structured Pith error with HTTP status, recovery hint, and secret-scrubbed message.
#[derive(Debug, Clone, Error, Serialize, Deserialize)]
#[error("{message}")]
pub struct PithError {
    pub code: ErrorCode,
    pub message: String,
    pub http_status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery_hint: Option<String>,
}

impl PithError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        let scrubbed = scrub_secrets(&message.into());
        Self {
            code,
            message: scrubbed,
            http_status: code.http_status(),
            recovery_hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.recovery_hint = Some(scrub_secrets(&hint.into()));
        self
    }

    /// Returns a log-safe single-line representation guaranteed to scrub secrets.
    pub fn safe_log_message(&self) -> String {
        let msg = scrub_secrets(&self.message);
        match &self.recovery_hint {
            Some(hint) => format!(
                "[{}] (http {}): {} | hint: {}",
                self.code.as_str(),
                self.http_status,
                msg,
                scrub_secrets(hint)
            ),
            None => format!(
                "[{}] (http {}): {}",
                self.code.as_str(),
                self.http_status,
                msg
            ),
        }
    }

    /// Converts into an OpenAI-compatible JSON error envelope.
    pub fn to_openai_envelope(&self) -> OpenAiErrorEnvelope {
        OpenAiErrorEnvelope {
            error: OpenAiErrorBody {
                message: self.message.clone(),
                error_type: self.code.openai_error_type().to_string(),
                param: None,
                code: Some(self.code.as_str().to_string()),
                recovery_hint: self.recovery_hint.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenAiErrorEnvelope {
    pub error: OpenAiErrorBody,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenAiErrorBody {
    pub message: String,
    #[serde(rename = "type")]
    pub error_type: String,
    pub param: Option<String>,
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery_hint: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_scrubs_secrets_in_message_and_hint() {
        let fake_key = format!("{}abcdef1234567890abcdef", crate::API_KEY_PREFIX);
        let err = PithError::new(ErrorCode::Unauthorized, format!("bad key {fake_key}"))
            .with_hint("do not pass Bearer secret_token_xyz");

        assert!(!err.message.contains("abcdef1234567890"));
        assert!(!err.safe_log_message().contains("secret_token_xyz"));
        assert!(err.message.contains("pith_live_[REDACTED]"));
    }

    #[test]
    fn openai_envelope_preserves_code_and_status() {
        let err = PithError::new(
            ErrorCode::PublicNetworkForbidden,
            "public IP blocked by LAN-only policy",
        )
        .with_hint("connect from loopback or a private RFC1918 LAN address");

        assert_eq!(err.http_status, 403);
        let env = err.to_openai_envelope();
        assert_eq!(env.error.error_type, "permission_error");
        assert_eq!(env.error.code.as_deref(), Some("public_network_forbidden"));
        assert!(env.error.recovery_hint.is_some());
    }
}
