use super::StoreError;
use serde::Serialize;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};

pub(super) async fn append_tx<T: Serialize>(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    workflow_id: &str,
    cursor: u64,
    event_type: &str,
    payload: &T,
    created_at: &str,
) -> Result<(), StoreError> {
    let cursor = i64::try_from(cursor).map_err(|_| StoreError::invalid("event_cursor_overflow"))?;
    let payload =
        serde_json::to_string(payload).map_err(|_| StoreError::invalid("invalid_event"))?;
    sqlx::query(
        "INSERT INTO work_events \
         (owner_id, work_id, cursor, event_type, payload_json, created_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(owner)
    .bind(workflow_id)
    .bind(cursor)
    .bind(event_type)
    .bind(payload)
    .bind(created_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn bump_workflow(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    workflow_id: &str,
    event_type: &str,
    payload: &Value,
    at: &str,
) -> Result<u64, StoreError> {
    let changed = sqlx::query(
        "UPDATE works SET work_version = work_version + 1, \
            event_cursor = event_cursor + 1, updated_at = ? \
         WHERE owner_id = ? AND work_id = ?",
    )
    .bind(at)
    .bind(owner)
    .bind(workflow_id)
    .execute(&mut **tx)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(StoreError::NotFound);
    }
    let cursor: i64 =
        sqlx::query_scalar("SELECT event_cursor FROM works WHERE owner_id = ? AND work_id = ?")
            .bind(owner)
            .bind(workflow_id)
            .fetch_one(&mut **tx)
            .await?;
    let cursor = u64::try_from(cursor).map_err(|_| StoreError::Corrupt("event cursor"))?;
    append_tx(tx, owner, workflow_id, cursor, event_type, payload, at).await?;
    Ok(cursor)
}
