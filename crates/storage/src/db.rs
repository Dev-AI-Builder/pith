use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use pith_common::{ErrorCode, PithError, Result};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;

/// Managed SQLite connection pool with WAL mode, foreign keys, and versioned migrations.
#[derive(Debug, Clone)]
pub struct Database {
    pool: SqlitePool,
}

impl Database {
    /// Opens (or creates) a SQLite database file, configures safe pragmas, and runs migrations.
    pub async fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    PithError::new(
                        ErrorCode::StorageError,
                        format!(
                            "failed to create database directory '{}': {e}",
                            parent.display()
                        ),
                    )
                })?;
            }
        }

        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5));

        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await
            .map_err(|e| map_sqlx_err("failed to open sqlite database", e))?;

        let db = Self { pool };
        db.migrate().await?;
        Ok(db)
    }

    /// Opens an isolated in-memory SQLite database (primarily for tests).
    pub async fn open_in_memory() -> Result<Self> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(|e| map_sqlx_err("invalid in-memory sqlite url", e))?
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(|e| map_sqlx_err("failed to open in-memory sqlite database", e))?;

        let db = Self { pool };
        db.migrate().await?;
        Ok(db)
    }

    /// Runs all pending embedded SQLx migrations idempotently.
    pub async fn migrate(&self) -> Result<()> {
        sqlx::migrate!("./migrations")
            .run(&self.pool)
            .await
            .map_err(|e| {
                PithError::new(
                    ErrorCode::StorageError,
                    format!("database migration failed: {e}"),
                )
            })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Lists user table names present in the database (used by diagnostics and tests).
    pub async fn list_tables(&self) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_sqlx_err("failed to list tables", e))?;

        Ok(rows.into_iter().map(|(name,)| name).collect())
    }

    /// Lists column names for a given table (only accepts known static identifiers in internal use).
    pub async fn list_columns(&self, table: &str) -> Result<Vec<String>> {
        let query: &'static str = match table {
            "models" => "PRAGMA table_info(models)",
            "model_presets" => "PRAGMA table_info(model_presets)",
            "api_keys" => "PRAGMA table_info(api_keys)",
            "settings" => "PRAGMA table_info(settings)",
            "requests" => "PRAGMA table_info(requests)",
            "server_sessions" => "PRAGMA table_info(server_sessions)",
            _ => {
                return Err(PithError::new(
                    ErrorCode::InvalidRequest,
                    format!("unknown table '{table}'"),
                ));
            }
        };
        let rows: Vec<(i64, String, String, i64, Option<String>, i64)> = sqlx::query_as(query)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| map_sqlx_err("failed to inspect table columns", e))?;

        Ok(rows.into_iter().map(|(_, name, _, _, _, _)| name).collect())
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

pub(crate) fn map_sqlx_err(context: &str, err: sqlx::Error) -> PithError {
    PithError::new(ErrorCode::StorageError, format!("{context}: {err}"))
}
