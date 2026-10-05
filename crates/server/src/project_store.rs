use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

pub(crate) async fn project_exists(pool: &SqlitePool, id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

/// Fails with `NotFound` unless project `id` exists.
pub(crate) async fn ensure_project(pool: &SqlitePool, id: &str) -> Result<()> {
    if project_exists(pool, id).await? {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("project {id} not found")))
    }
}
