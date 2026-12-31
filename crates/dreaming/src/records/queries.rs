use sqlx::SqlitePool;

use rushdino_common::Result;

use super::{map_change, DreamChange, CHANGE_COLUMNS};

/// The journal of dream changes, newest first.
pub async fn journal(pool: &SqlitePool, limit: i64) -> Result<Vec<DreamChange>> {
    sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes ORDER BY created_at DESC, rowid DESC LIMIT ?1"
    ))
    .bind(limit)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_change)
    .collect()
}
