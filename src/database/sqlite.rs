use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    SqlitePool,
};
use std::{path::Path, str::FromStr, time::Duration};

use crate::pkg::errors::AppError;

/// Creates an embedded SQLite connection pool with WAL mode and foreign keys enabled.
/// Automatically creates parent directories for file-backed database URLs.
pub async fn create_sqlite_pool(database_url: &str) -> Result<SqlitePool, AppError> {
    ensure_sqlite_parent_dir(database_url)?;

    let options = SqliteConnectOptions::from_str(database_url)
        .map_err(|e| AppError::internal(format!("Invalid SQLite database URL: {}", e)))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    SqlitePoolOptions::new()
        .max_connections(5)
        .min_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await
        .map_err(AppError::Database)
}

fn ensure_sqlite_parent_dir(database_url: &str) -> Result<(), AppError> {
    if database_url.contains(":memory:") {
        return Ok(());
    }
    let without_scheme = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"));
    let Some(rest) = without_scheme else {
        return Ok(());
    };
    let raw_path = rest.split('?').next().unwrap_or(rest);
    if raw_path.is_empty() || raw_path == ":memory:" {
        return Ok(());
    }
    if let Some(parent) = Path::new(raw_path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AppError::internal(format!(
                    "Failed to create SQLite directory '{}': {}",
                    parent.display(),
                    e
                ))
            })?;
        }
    }
    Ok(())
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<(), AppError> {
    sqlx::migrate!("./migrations")
        .run(pool)
        .await
        .map_err(|e| AppError::internal(format!("Database migration failed: {}", e)))?;

    Ok(())
}

pub async fn revert_migration(pool: &SqlitePool, target_version: i64) -> Result<(), AppError> {
    sqlx::migrate!("./migrations")
        .undo(pool, target_version)
        .await
        .map_err(|e| AppError::internal(format!("Database rollback failed: {}", e)))?;

    Ok(())
}

pub async fn revert_last_migration(pool: &SqlitePool) -> Result<(), AppError> {
    let migrator = sqlx::migrate!("./migrations");

    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT version FROM _sqlx_migrations WHERE success = 1 ORDER BY version DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .unwrap_or(None);

    let current_version = match row {
        Some((v,)) => v,
        None => {
            tracing::info!("No applied migrations found to revert.");
            return Ok(());
        }
    };

    let mut versions: Vec<i64> = migrator.iter().map(|m| m.version).collect();
    versions.sort_unstable();

    let target_version = versions
        .iter()
        .copied()
        .rfind(|&v| v < current_version)
        .unwrap_or(0);

    tracing::info!(
        current_version = current_version,
        target_version = target_version,
        "Reverting migration..."
    );

    migrator
        .undo(pool, target_version)
        .await
        .map_err(|e| AppError::internal(format!("Database rollback failed: {}", e)))?;

    tracing::info!(
        reverted_version = current_version,
        now_at_version = target_version,
        "Successfully rolled back migration"
    );

    Ok(())
}
