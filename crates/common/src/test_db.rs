//! Independent test databases copied from an immutable, fully migrated empty schema.
//! Migration tests must use `db` directly rather than these fixtures.
use std::{path::Path, time::Duration};

use sqlx::{
    sqlite::{
        SqliteConnectOptions, SqliteJournalMode, SqliteOwnedBuf, SqlitePoolOptions,
        SqliteSynchronous,
    },
    ConnectOptions, Connection, SqlitePool,
};
use tokio::sync::OnceCell;

use crate::{db, Result};

async fn snapshot() -> Result<&'static Vec<u8>> {
    static SEED: OnceCell<Vec<u8>> = OnceCell::const_new();
    SEED.get_or_try_init(|| async {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        db::run_migrations(&pool).await?;
        let image = pool.acquire().await?.serialize(None).await?.to_vec();
        pool.close().await;
        Ok(image)
    })
    .await
}

/// Fast SQLite pool for temporary test databases: skips fsync and large mmap reservations.
async fn init_test_file_pool(db_path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .disable_statement_logging()
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Off)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10))
        .pragma("temp_store", "memory");

    let pool = SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(5))
        .after_release(|connection, _| {
            Box::pin(async move {
                if connection.is_in_transaction() {
                    // Flush a dropped guard's rollback before rejecting an orphaned BEGIN.
                    connection.ping().await?;
                }
                Ok(!connection.is_in_transaction())
            })
        })
        .connect_with(options)
        .await?;

    Ok(pool)
}

/// A fresh single-connection in-memory fixture, never a shared writable database.
pub async fn memory_pool() -> Result<SqlitePool> {
    let image = SqliteOwnedBuf::try_from(snapshot().await?.as_slice())?;
    let options = SqliteConnectOptions::new()
        .filename(":memory:")
        .foreign_keys(true)
        .disable_statement_logging();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    pool.acquire()
        .await?
        .deserialize(None, image, false)
        .await?;
    Ok(pool)
}

/// Seed only absent files; existing data and history still pass the production migrator.
pub async fn file_pool(path: &Path) -> Result<SqlitePool> {
    let existed = path.exists();
    if !existed {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(path, snapshot().await?).await?;
    }
    let pool = init_test_file_pool(path).await?;
    if existed {
        db::run_migrations(&pool).await?;
    }
    Ok(pool)
}

#[cfg(test)]
#[path = "test_db_tests.rs"]
mod tests;
