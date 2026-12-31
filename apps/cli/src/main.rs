use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use pith_auth::CreateApiKeyRequest;
use pith_common::{AppConfig, KeyScope};
use pith_core::PithCore;
use pith_hardware::HardwareProbe;
use pith_model_manager::import_local_model;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Parser)]
#[command(
    name = "pith",
    version,
    about = "Pith — Offline-first, LAN-only local AI runtime and OpenAI-compatible API gateway."
)]
struct Cli {
    /// Optional path to a TOML configuration file.
    #[arg(long, env = "PITH_CONFIG")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Validate config, run migrations, and display LAN-only runtime & hardware status.
    Info,
    /// Start the strictly LAN-only OpenAI-compatible API gateway.
    Serve {
        /// Literal loopback or RFC1918/ULA LAN IP address (never 0.0.0.0 or public IP).
        #[arg(long)]
        host: Option<String>,
        /// Port to bind (1-65535).
        #[arg(long)]
        port: Option<u16>,
        /// Explicitly opt in to LAN mode (requires pith_live_ API key auth).
        #[arg(long, default_value_t = false)]
        lan: bool,
        /// Enable interactive /openapi.json document for implemented endpoints.
        #[arg(long, default_value_t = false)]
        openapi: bool,
    },
    /// Manage local GGUF models.
    Models {
        #[command(subcommand)]
        action: ModelCommands,
    },
    /// Manage scoped `pith_live_` API keys.
    Keys {
        #[command(subcommand)]
        action: KeyCommands,
    },
    /// Show live server health and local request statistics.
    Status {
        /// Base URL of a running local/LAN Pith server.
        #[arg(long, default_value = "http://127.0.0.1:1234")]
        url: String,
    },
    /// Send a streaming chat completion request to a running local/LAN Pith server.
    Chat {
        /// Base URL of the local/LAN Pith server.
        #[arg(long, default_value = "http://127.0.0.1:1234")]
        url: String,
        /// Model name or ID.
        #[arg(long)]
        model: String,
        /// User prompt.
        prompt: String,
        /// Optional Bearer API key (mandatory on LAN).
        #[arg(long, env = "PITH_API_KEY")]
        api_key: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ModelCommands {
    /// List installed local models.
    List,
    /// Validate, hash (SHA-256), and import a local GGUF file.
    Import {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Remove a model record from SQLite (does not delete weights on disk).
    Rm { id: String },
}

#[derive(Debug, Subcommand)]
enum KeyCommands {
    /// Create a new scoped API key (secret is displayed ONCE).
    Create {
        #[arg(long)]
        name: String,
        #[arg(long = "scope", default_value = "inference")]
        scopes: Vec<String>,
        #[arg(long)]
        rpm: Option<u32>,
        #[arg(long)]
        tpm: Option<u32>,
    },
    /// List API key metadata (never displays secrets).
    List,
    /// Revoke an API key immediately.
    Revoke { id: String },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    let mut config = match cli.config {
        Some(path) => match AppConfig::load_from_file(&path) {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("Error: {}", err.safe_log_message());
                return ExitCode::FAILURE;
            }
        },
        None => AppConfig::default(),
    };

    if let Commands::Serve {
        ref host,
        port,
        lan,
        openapi,
    } = cli.command
    {
        if let Some(h) = host {
            config.server.bind_host = h.clone();
        }
        if let Some(p) = port {
            config.server.port = p;
        }
        if lan {
            config.server.lan_enabled = true;
            config.server.require_auth_on_lan = true;
        }
        if openapi {
            config.server.openapi_enabled = true;
        }
    }

    match cli.command {
        Commands::Status { url } => return run_status(&url).await,
        Commands::Chat {
            url,
            model,
            prompt,
            api_key,
        } => return run_chat(&url, &model, &prompt, api_key.as_deref()).await,
        _ => {}
    }

    let core = match PithCore::bootstrap(config).await {
        Ok(c) => c,
        Err(err) => {
            eprintln!("Error: {}", err.safe_log_message());
            return ExitCode::FAILURE;
        }
    };

    let code = match cli.command {
        Commands::Info => {
            let hw = core.hardware().probe();
            println!("Pith v{}", env!("CARGO_PKG_VERSION"));
            println!("Bind address:      {}", core.network_policy().bind_addr);
            println!("API base URL:      {}", core.api_plan().base_url());
            println!("LAN mode enabled:  {}", core.network_policy().lan_enabled);
            println!(
                "LAN-only lock:     {}",
                core.config().server.lan_only_enforced
            );
            println!(
                "Auth on LAN:       {}",
                core.network_policy().require_auth_on_lan
            );
            println!("Offline-only:      {}", core.config().privacy.offline_only);
            println!(
                "CPU logical cores: {}",
                hw.cpu_logical_cores.display_or_unavailable()
            );
            println!(
                "Total RAM (bytes): {}",
                hw.total_ram_bytes.display_or_unavailable()
            );
            println!(
                "GPU:               {}",
                hw.gpu_name.display_or_unavailable()
            );
            println!(
                "Database path:     {}",
                core.config().storage.database_path.display()
            );
            println!(
                "Models directory:  {}",
                core.config().storage.models_dir.display()
            );
            ExitCode::SUCCESS
        }
        Commands::Serve { .. } => {
            if core.network_policy().lan_enabled {
                eprintln!(
                    "SECURITY NOTICE: LAN mode enabled on {}. Only private RFC1918/ULA peers are accepted, and pith_live_ API key authentication is mandatory. Public internet access is blocked.",
                    core.network_policy().bind_addr
                );
            }
            let shutdown = CancellationToken::new();
            let shutdown_sig = shutdown.clone();
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                shutdown_sig.cancel();
            });
            match core.serve(shutdown).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("Server error: {}", err.safe_log_message());
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Models { action } => match action {
            ModelCommands::List => match core.database().list_models().await {
                Ok(models) => {
                    if models.is_empty() {
                        println!("No local models installed.");
                    } else {
                        for m in models {
                            println!(
                                "{}  {}  {}  {} bytes  {}",
                                m.id,
                                m.name,
                                m.quantization.as_deref().unwrap_or("unknown"),
                                m.size_bytes,
                                m.file_path
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {}", err.safe_log_message());
                    ExitCode::FAILURE
                }
            },
            ModelCommands::Import { path, name } => {
                match import_local_model(core.database(), &path, name).await {
                    Ok(rec) => {
                        println!(
                            "Imported model {} ({}) [{}]",
                            rec.name,
                            rec.id,
                            rec.quantization.as_deref().unwrap_or("unknown")
                        );
                        ExitCode::SUCCESS
                    }
                    Err(err) => {
                        eprintln!("Error: {}", err.safe_log_message());
                        ExitCode::FAILURE
                    }
                }
            }
            ModelCommands::Rm { id } => match core.database().delete_model(&id).await {
                Ok(n) => {
                    println!("Removed {n} model record(s).");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {}", err.safe_log_message());
                    ExitCode::FAILURE
                }
            },
        },
        Commands::Keys { action } => match action {
            KeyCommands::Create {
                name,
                scopes,
                rpm,
                tpm,
            } => {
                let parsed_scopes: Vec<KeyScope> = scopes
                    .iter()
                    .filter_map(|s| match s.as_str() {
                        "inference" => Some(KeyScope::Inference),
                        "models:read" => Some(KeyScope::ModelsRead),
                        "admin" => Some(KeyScope::Admin),
                        _ => None,
                    })
                    .collect();
                match core
                    .auth()
                    .create_key(CreateApiKeyRequest {
                        name,
                        scopes: parsed_scopes,
                        model_allowlist: None,
                        rpm_limit: rpm,
                        tpm_limit: tpm,
                        expires_at: None,
                    })
                    .await
                {
                    Ok(created) => {
                        println!(
                            "Created API key: {} ({})",
                            created.record.name, created.record.id
                        );
                        println!("Prefix: {}", created.record.key_prefix);
                        println!("SECRET (shown ONCE — store safely):");
                        println!("{}", created.plaintext_key.expose());
                        ExitCode::SUCCESS
                    }
                    Err(err) => {
                        eprintln!("Error: {}", err.safe_log_message());
                        ExitCode::FAILURE
                    }
                }
            }
            KeyCommands::List => match core.auth().list_keys().await {
                Ok(keys) => {
                    if keys.is_empty() {
                        println!("No API keys created.");
                    } else {
                        for k in keys {
                            let status = if k.revoked_at.is_some() {
                                "revoked"
                            } else {
                                "active"
                            };
                            println!(
                                "{}  {}  {}  [{}]  reqs={}  tokens={}",
                                k.id,
                                k.name,
                                k.key_prefix,
                                status,
                                k.total_requests,
                                k.total_tokens
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Error: {}", err.safe_log_message());
                    ExitCode::FAILURE
                }
            },
            KeyCommands::Revoke { id } => match core.auth().revoke_key(&id).await {
                Ok(true) => {
                    println!("Revoked key {id}.");
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    println!("Key {id} was not found or already revoked.");
                    ExitCode::FAILURE
                }
                Err(err) => {
                    eprintln!("Error: {}", err.safe_log_message());
                    ExitCode::FAILURE
                }
            },
        },
        Commands::Status { .. } | Commands::Chat { .. } => ExitCode::SUCCESS,
    };

    core.shutdown().await;
    code
}

async fn run_status(base_url: &str) -> ExitCode {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let url = format!("{}/health", base_url.trim_end_matches('/'));
    match client.get(&url).send().await {
        Ok(resp) => {
            let status = resp.status();
            let lan_hdr = resp
                .headers()
                .get("x-pith-lan-only")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("unknown")
                .to_string();
            let body = resp.text().await.unwrap_or_default();
            println!("HTTP {status} | LAN-only header: {lan_hdr} | {body}");
            if status.is_success() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!("Failed to reach {url}: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run_chat(base_url: &str, model: &str, prompt: &str, api_key: Option<&str>) -> ExitCode {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let url = format!("{}/v1/chat/completions", base_url.trim_end_matches('/'));
    let mut req = client.post(&url).json(&serde_json::json!({
        "model": model,
        "stream": true,
        "messages": [{ "role": "user", "content": prompt }],
    }));
    if let Some(k) = api_key {
        req = req.bearer_auth(k);
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Request failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        eprintln!("HTTP {status}: {body}");
        return ExitCode::FAILURE;
    }

    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    while let Some(Ok(chunk)) = stream.next().await {
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim().to_string();
            buf.drain(..=pos);
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim();
                if data == "[DONE]" {
                    println!();
                    return ExitCode::SUCCESS;
                }
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
                    if let Some(txt) = json["choices"][0]["delta"]["content"].as_str() {
                        print!("{txt}");
                        let _ = std::io::stdout().flush();
                    }
                }
            }
        }
    }
    println!();
    ExitCode::SUCCESS
}
