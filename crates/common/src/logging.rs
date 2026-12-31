use tracing_subscriber::EnvFilter;

use crate::config::LoggingConfig;
use crate::error::{ErrorCode, PithError, Result};

/// Initializes global structured `tracing` subscriber idempotently.
///
/// If a subscriber is already registered (e.g. during parallel tests), this
/// returns `Ok(())` without failing.
pub fn init_tracing(config: &LoggingConfig) -> Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(&config.level))
        .map_err(|e| {
            PithError::new(
                ErrorCode::InvalidConfig,
                format!("invalid logging level '{}': {e}", config.level),
            )
        })?;

    if config.json_format {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .with_target(true)
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_target(true)
            .try_init();
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_tracing_accepts_valid_level_and_rejects_invalid() {
        let ok = LoggingConfig {
            level: "info".to_string(),
            json_format: false,
        };
        assert!(init_tracing(&ok).is_ok());

        let bad = LoggingConfig {
            level: "not_a_real_directive[[[".to_string(),
            json_format: false,
        };
        // Only check error when RUST_LOG is unset so env doesn't mask the directive.
        if std::env::var_os("RUST_LOG").is_none() {
            assert!(init_tracing(&bad).is_err());
        }
    }
}
