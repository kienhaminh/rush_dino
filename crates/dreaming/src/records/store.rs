use rushdino_common::{AppError, Result};
use sqlx::{Sqlite, Transaction};

use super::{map_change, to_json, DreamChange, CHANGE_COLUMNS};

pub(crate) async fn insert_change(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
) -> Result<()> {
    sqlx::query(&format!(
        "INSERT INTO dream_changes ({CHANGE_COLUMNS}) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,NULL,NULL,?16)"
    ))
    .bind(&change.id)
    .bind(&change.dream_id)
    .bind(&change.operation)
    .bind(&change.record_id)
    .bind(to_json(&change.inputs))
    .bind(change.base_version)
    .bind(&change.text)
    .bind(change.detail.to_string())
    .bind(to_json(&change.evidence))
    .bind(&change.status)
    .bind(&change.reason)
    .bind(&change.created_at)
    .bind(&change.decided_at)
    .bind(&change.gate)
    .bind(&change.gate_reason)
    .bind(&change.pin_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn change_in(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<DreamChange> {
    let row = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE id=?1"
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("dream change {id}")))?;
    map_change(&row)
}
