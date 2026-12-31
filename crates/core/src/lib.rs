use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use pith_api_server::{serve_until_shutdown, ApiServerPlan, AppState};
use pith_auth::AuthService;
use pith_common::{init_tracing, AppConfig, NetworkPolicy, Result, SessionId};
use pith_hardware::SystemHardwareProbe;
use pith_runtime::{InferenceEngine, LlamaServerEngine};
use pith_scheduler::{RequestScheduler, SchedulerConfig};
use pith_storage::Database;
use tokio_util::sync::CancellationToken;
use tracing::info;

/// Shared Pith application core managing config validation, storage, auth,
/// hardware probing, inference engine lifecycle, and LAN-only API server.
pub struct PithCore {
    config: AppConfig,
    network_policy: NetworkPolicy,
    api_plan: ApiServerPlan,
    database: Database,
    auth: AuthService,
    hardware: Arc<SystemHardwareProbe>,
    engine: Arc<dyn InferenceEngine>,
    scheduler: RequestScheduler,
}

impl std::fmt::Debug for PithCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PithCore")
            .field("network_policy", &self.network_policy)
            .field("api_plan", &self.api_plan)
            .finish()
    }
}

impl PithCore {
    /// Validates configuration (including hard LAN-only enforcement), initializes
    /// structured logging, opens/migrates SQLite, and prepares the inference engine.
    pub async fn bootstrap(config: AppConfig) -> Result<Self> {
        let network_policy = config.validate()?;
        init_tracing(&config.logging)?;
        let api_plan = ApiServerPlan::from_server_config(&config.server)?;
        let database = Database::open(&config.storage.database_path).await?;
        let auth = AuthService::new(database.clone());
        let hardware = Arc::new(SystemHardwareProbe::new());

        let llama_bin =
            LlamaServerEngine::detect_binary().unwrap_or_else(|| PathBuf::from("llama-server"));
        let engine: Arc<dyn InferenceEngine> = Arc::new(LlamaServerEngine::new(
            llama_bin,
            4096,
            config.runtime.cpu_threads,
        ));

        let scheduler = RequestScheduler::new(SchedulerConfig {
            max_queue_depth: config.runtime.max_queue_depth,
            request_timeout: Duration::from_secs(config.runtime.request_timeout_secs),
        });

        info!(
            bind_addr = %network_policy.bind_addr,
            lan_enabled = network_policy.lan_enabled,
            offline_only = config.privacy.offline_only,
            "Pith core bootstrapped"
        );

        Ok(Self {
            config,
            network_policy,
            api_plan,
            database,
            auth,
            hardware,
            engine,
            scheduler,
        })
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn network_policy(&self) -> &NetworkPolicy {
        &self.network_policy
    }

    pub fn api_plan(&self) -> &ApiServerPlan {
        &self.api_plan
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    pub fn auth(&self) -> &AuthService {
        &self.auth
    }

    pub fn hardware(&self) -> &SystemHardwareProbe {
        &self.hardware
    }

    /// Starts the strictly LAN-only Axum API gateway until `shutdown` is triggered.
    pub async fn serve(&self, shutdown: CancellationToken) -> Result<()> {
        let state = AppState {
            plan: self.api_plan.clone(),
            db: self.database.clone(),
            auth: self.auth.clone(),
            engine: self.engine.clone(),
            scheduler: self.scheduler.clone(),
            hardware: self.hardware.clone(),
            session_id: SessionId::new(),
            started_at: Instant::now(),
            started_at_rfc3339: Utc::now().to_rfc3339(),
            models_dir: self.config.storage.models_dir.clone(),
        };
        serve_until_shutdown(state, shutdown).await
    }

    pub async fn shutdown(self) {
        info!("Shutting down Pith core");
        let _ = self.engine.unload_model().await;
        self.database.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn bootstrap_and_shutdown_run_fully_offline() {
        let dir = tempdir().expect("tempdir");
        let cfg = AppConfig::with_base_dir(dir.path());
        let core = PithCore::bootstrap(cfg).await.expect("bootstrap");

        assert_eq!(
            core.network_policy().bind_addr.to_string(),
            "127.0.0.1:1234"
        );
        assert!(!core.network_policy().lan_enabled);
        assert!(core.config().privacy.offline_only);
        assert!(!core.config().privacy.log_prompt_bodies);

        let tables = core.database().list_tables().await.expect("tables");
        assert!(tables.contains(&"models".to_string()));
        assert!(tables.contains(&"api_keys".to_string()));

        core.shutdown().await;
    }
}
