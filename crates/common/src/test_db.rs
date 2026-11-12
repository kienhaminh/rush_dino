//! Independent test databases copied from an immutable, fully migrated empty schema.
//! Migration tests must use `db` directly rather than these fixtures.
use std::path::Path;

use sqlx::{sqlite::SqliteOwnedBuf, sqlite::SqlitePoolOptions, SqlitePool};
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

/// A fresh single-connection in-memory fixture, never a shared writable database.
pub async fn memory_pool() -> Result<SqlitePool> {
    let image = SqliteOwnedBuf::try_from(snapshot().await?.as_slice())?;
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await?;
    pool.acquire()
        .await?
        .deserialize(None, image, false)
        .await?;
    db::run_migrations(&pool).await?;
    Ok(pool)
}

/// Seed only absent files; existing data and history still pass the production migrator.
pub async fn file_pool(path: &Path) -> Result<SqlitePool> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(path, snapshot().await?).await?;
    }
    let pool = db::init_pool(path).await?;
    db::run_migrations(&pool).await?;
    Ok(pool)
}

#[cfg(test)]
#[path = "test_db_tests.rs"]
mod tests;
