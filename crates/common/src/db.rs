//! Authoritative SQLite pool initialization and baseline schema migrations.
use std::{ffi::OsString, path::Path, str::FromStr};

use sqlx::{
    ConnectOptions, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};

use crate::{
    constants::{DB_ACQUIRE_TIMEOUT, DB_BUSY_TIMEOUT, DB_MAX_CONNECTIONS},
    error::{AppError, Result},
};

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Opens a SQLite pool from a URL (e.g. `sqlite://path/to/sessions.db` or `sqlite::memory:`).
pub async fn open_pool(database_url: &str) -> Result<SqlitePool> {
    let is_memory = database_url.contains(":memory:");
    let mut options = SqliteConnectOptions::from_str(database_url)
        .map_err(|e| AppError::Validation(format!("invalid sqlite url: {e}")))?
        .create_if_missing(true)
        .disable_statement_logging()
        .foreign_keys(true)
        .busy_timeout(DB_BUSY_TIMEOUT);
    if !is_memory {
        options = options
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
    }

    let pool = SqlitePoolOptions::new()
        .max_connections(if is_memory { 1 } else { DB_MAX_CONNECTIONS })
        .acquire_timeout(DB_ACQUIRE_TIMEOUT)
        .connect_with(options)
        .await?;
    Ok(pool)
}

/// Ensures parent directories exist, opens the SQLite file at `db_path`, and applies migrations.
pub async fn open_path(db_path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = db_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let url = format!("sqlite://{}", db_path.display());
    let pool = open_pool(&url).await?;
    if let Err(err) = run_migrations(&pool).await {
        pool.close().await;
        return Err(err);
    }
    Ok(pool)
}

/// Deletes the SQLite database file and its `-wal`/`-shm` sidecars if they exist.
pub async fn reset_file(db_path: &Path) -> Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut raw = OsString::from(db_path.as_os_str());
        raw.push(suffix);
        match tokio::fs::remove_file(&raw).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

/// Opens `db_path` in dev mode, wiping and recreating the database if migrations or schema conflict.
pub async fn open_dev(db_path: &Path) -> Result<SqlitePool> {
    match open_path(db_path).await {
        Ok(pool) => Ok(pool),
        Err(err @ (AppError::Migrate(_) | AppError::Db(_))) => {
            tracing::warn!(
                path = %db_path.display(),
                error = %err,
                "dev database migration conflict detected; resetting and re-migrating"
            );
            reset_file(db_path).await?;
            open_path(db_path).await
        }
        Err(err) => Err(err),
    }
}

/// Applies all embedded SQLite migrations idempotently.
pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    MIGRATOR.run(pool).await?;
    Ok(())
}
