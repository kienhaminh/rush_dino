use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use super::{
    map_change, map_record, DerivedRecord, DreamChange, RegressionCase, CHANGE_COLUMNS,
    RECORD_COLUMNS,
};

/// Records, oldest first, without the deleted ones.
pub async fn list(pool: &SqlitePool) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE status<>'deleted' \
         ORDER BY created_at, id"
    ))
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The comprehension cases Guidance item `record_id` passed, oldest first.
pub async fn cases(pool: &SqlitePool, record_id: &str) -> Result<Vec<RegressionCase>> {
    sqlx::query(
        "SELECT change_id, episode, applies, model, passed, created_at, bot_id FROM dream_regression_cases \
         WHERE record_id=?1 ORDER BY created_at, rowid",
    )
    .bind(record_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| {
        Ok(RegressionCase {
            change_id: row.try_get("change_id")?,
            bot_id: row.try_get("bot_id")?,
            episode: row.try_get("episode")?,
            applies: row.try_get("applies")?,
            model: row.try_get("model")?,
            passed: row.try_get("passed")?,
            created_at: row.try_get("created_at")?,
        })
    })
    .collect()
}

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
