use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

use crate::error::{ErrorCode, PithError, Result};
use crate::network::{NetworkPolicy, DEFAULT_BIND_HOST, DEFAULT_BIND_PORT};

/// Top-level configuration for Pith.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub storage: StorageConfig,
    pub runtime: RuntimeConfig,
    pub logging: LoggingConfig,
    pub privacy: PrivacyConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        let base_dir = default_data_dir();
        Self {
            server: ServerConfig::default(),
            storage: StorageConfig::with_base_dir(&base_dir),
            runtime: RuntimeConfig::default(),
            logging: LoggingConfig::default(),
            privacy: PrivacyConfig::default(),
        }
    }
}

impl AppConfig {
    /// Builds a default configuration anchored under a specific base directory
    /// (useful for tests and portable installations).
    pub fn with_base_dir(base_dir: &Path) -> Self {
        Self {
            server: ServerConfig::default(),
            storage: StorageConfig::with_base_dir(base_dir),
            runtime: RuntimeConfig::default(),
            logging: LoggingConfig::default(),
            privacy: PrivacyConfig::default(),
        }
    }

    /// Loads configuration from a TOML file and validates every invariant.
    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            PithError::new(
                ErrorCode::InvalidConfig,
                format!("failed to read config file '{}': {e}", path.display()),
            )
        })?;
        let cfg: Self = toml::from_str(&raw).map_err(|e| {
            PithError::new(
                ErrorCode::InvalidConfig,
                format!("failed to parse config TOML: {e}"),
            )
            .with_hint("check TOML syntax and field types in your Pith configuration file")
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates all configuration invariants, including strict LAN-only networking.
    pub fn validate(&self) -> Result<NetworkPolicy> {
        if !self.server.lan_only_enforced {
            return Err(PithError::new(
                ErrorCode::PublicNetworkForbidden,
                "disabling server.lan_only_enforced is forbidden in Pith",
            )
            .with_hint("Pith is strictly restricted to loopback and private LAN access"));
        }

        if self.server.max_request_body_bytes == 0 {
            return Err(PithError::new(
                ErrorCode::InvalidConfig,
                "server.max_request_body_bytes must be greater than zero",
            ));
        }

        if self.runtime.max_queue_depth == 0 {
            return Err(PithError::new(
                ErrorCode::InvalidConfig,
                "runtime.max_queue_depth must be greater than zero",
            ));
        }

        let policy = NetworkPolicy::from_config(
            &self.server.bind_host,
            self.server.port,
            self.server.lan_enabled,
            self.server.require_auth_on_lan,
            self.server.reject_public_forwarded_headers,
        )?;

        if self.server.mdns_enabled && !self.server.lan_enabled {
            return Err(PithError::new(
                ErrorCode::InvalidConfig,
                "mDNS discovery can only be enabled when LAN mode is enabled",
            ));
        }

        if self.storage.database_path.as_os_str().is_empty() {
            return Err(PithError::new(
                ErrorCode::InvalidConfig,
                "storage.database_path cannot be empty",
            ));
        }

        if self.storage.models_dir.as_os_str().is_empty() {
            return Err(PithError::new(
                ErrorCode::InvalidConfig,
                "storage.models_dir cannot be empty",
            ));
        }

        Ok(policy)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ServerConfig {
    pub bind_host: String,
    pub port: u16,
    /// Opt-in flag to bind to an explicit RFC1918/ULA LAN interface IP.
    pub lan_enabled: bool,
    /// Hard safety lock: Pith refuses to serve on public/internet interfaces.
    pub lan_only_enforced: bool,
    /// Mandatory API key authentication when LAN mode is active.
    pub require_auth_on_lan: bool,
    /// Refuse reverse-proxy headers carrying non-LAN client IPs.
    pub reject_public_forwarded_headers: bool,
    /// Optional local-link mDNS announcement (`_pith._tcp.local.`).
    pub mdns_enabled: bool,
    /// Interactive local OpenAPI docs (disabled by default until explicitly enabled).
    pub openapi_enabled: bool,
    /// HTTP request payload cap (default 4 MiB).
    pub max_request_body_bytes: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_host: DEFAULT_BIND_HOST.to_string(),
            port: DEFAULT_BIND_PORT,
            lan_enabled: false,
            lan_only_enforced: true,
            require_auth_on_lan: true,
            reject_public_forwarded_headers: true,
            mdns_enabled: false,
            openapi_enabled: false,
            max_request_body_bytes: 4 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StorageConfig {
    pub database_path: PathBuf,
    pub models_dir: PathBuf,
}

impl StorageConfig {
    pub fn with_base_dir(base_dir: &Path) -> Self {
        Self {
            database_path: base_dir.join("data").join("pith.sqlite"),
            models_dir: base_dir.join("models"),
        }
    }
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self::with_base_dir(&default_data_dir())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RuntimeConfig {
    /// Bounded scheduler queue depth.
    pub max_queue_depth: usize,
    /// Per-request timeout in seconds.
    pub request_timeout_secs: u64,
    /// Optional CPU thread override (`None` = auto-detect).
    pub cpu_threads: Option<u16>,
    /// Optional memory cap in MiB (`None` = auto-estimate).
    pub memory_limit_mib: Option<u64>,
    /// Prefer hardware acceleration only when verified on the target device.
    pub allow_hardware_acceleration: bool,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_queue_depth: 16,
            request_timeout_secs: 300,
            cpu_threads: None,
            memory_limit_mib: None,
            allow_hardware_acceleration: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LoggingConfig {
    pub level: String,
    pub json_format: bool,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".to_string(),
            json_format: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PrivacyConfig {
    /// Offline-first invariant: no outbound network except explicit user downloads/updates.
    pub offline_only: bool,
    /// Never persist full prompt or response bodies by default.
    pub log_prompt_bodies: bool,
    /// Local request-metrics retention window in days.
    pub log_retention_days: u32,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            offline_only: true,
            log_prompt_bodies: false,
            log_retention_days: 30,
        }
    }
}

/// Resolves the platform-appropriate default base directory for Pith.
pub fn default_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("pith")
}

/// Validates that `candidate` resolves strictly inside `base_dir` and contains
/// no path-traversal (`..`) components or null bytes.
pub fn validate_path_within(base_dir: &Path, candidate: &Path) -> Result<PathBuf> {
    if candidate.to_string_lossy().contains('\0') {
        return Err(PithError::new(
            ErrorCode::PathTraversal,
            "path contains illegal null byte",
        ));
    }

    for component in candidate.components() {
        if matches!(component, Component::ParentDir) {
            return Err(PithError::new(
                ErrorCode::PathTraversal,
                "path traversal ('..') is not allowed",
            )
            .with_hint("provide a path strictly inside the configured directory"));
        }
    }

    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base_dir.join(candidate)
    };

    if !joined.starts_with(base_dir) {
        return Err(PithError::new(
            ErrorCode::PathTraversal,
            "resolved path escapes the allowed base directory",
        ));
    }

    // If both exist on disk, verify symlink-resolved canonical paths as well.
    if base_dir.exists() && joined.exists() {
        let canon_base = base_dir.canonicalize().map_err(|e| {
            PithError::new(
                ErrorCode::InvalidConfig,
                format!("failed to canonicalize base dir: {e}"),
            )
        })?;
        let canon_target = joined.canonicalize().map_err(|e| {
            PithError::new(
                ErrorCode::PathTraversal,
                format!("failed to canonicalize target path: {e}"),
            )
        })?;
        if !canon_target.starts_with(&canon_base) {
            return Err(PithError::new(
                ErrorCode::PathTraversal,
                "canonical path escapes the allowed base directory",
            ));
        }
        return Ok(canon_target);
    }

    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn default_config_is_strictly_local_and_offline() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.server.bind_host, "127.0.0.1");
        assert_eq!(cfg.server.port, 1234);
        assert!(!cfg.server.lan_enabled);
        assert!(cfg.server.lan_only_enforced);
        assert!(cfg.server.require_auth_on_lan);
        assert!(cfg.privacy.offline_only);
        assert!(!cfg.privacy.log_prompt_bodies);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn cannot_disable_lan_only_enforcement() {
        let mut cfg = AppConfig::default();
        cfg.server.lan_only_enforced = false;
        let err = cfg.validate().expect_err("must reject disabling lan_only");
        assert_eq!(err.code, ErrorCode::PublicNetworkForbidden);
    }

    #[test]
    fn mdns_requires_lan_mode() {
        let mut cfg = AppConfig::default();
        cfg.server.mdns_enabled = true;
        let err = cfg.validate().expect_err("mdns requires lan_enabled");
        assert_eq!(err.code, ErrorCode::InvalidConfig);
    }

    #[test]
    fn load_toml_config_overrides_defaults() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("pith.toml");
        std::fs::write(
            &path,
            r#"
[server]
bind_host = "192.168.1.15"
port = 1234
lan_enabled = true
require_auth_on_lan = true
mdns_enabled = true
"#,
        )
        .expect("write config");

        let cfg = AppConfig::load_from_file(&path).expect("valid config");
        assert_eq!(cfg.server.bind_host, "192.168.1.15");
        assert!(cfg.server.lan_enabled);
        assert!(cfg.server.mdns_enabled);
    }

    #[test]
    fn path_validation_blocks_traversal_and_escape() {
        let dir = tempdir().expect("tempdir");
        let base = dir.path().join("models");
        std::fs::create_dir_all(&base).expect("create models dir");

        let ok = validate_path_within(&base, Path::new("small/model.gguf")).expect("valid child");
        assert!(ok.starts_with(&base));

        let err_parent =
            validate_path_within(&base, Path::new("../secret.gguf")).expect_err("block ..");
        assert_eq!(err_parent.code, ErrorCode::PathTraversal);

        let err_abs =
            validate_path_within(&base, Path::new("/etc/passwd")).expect_err("block abs escape");
        assert_eq!(err_abs.code, ErrorCode::PathTraversal);

        let err_null =
            validate_path_within(&base, Path::new("bad\0name.gguf")).expect_err("block null");
        assert_eq!(err_null.code, ErrorCode::PathTraversal);
    }
}
