use rushdino_common::{AppError, Result};
use sqlx::{Sqlite, Transaction};

use super::{
    map_change, map_record, to_json, DerivedRecord, DreamChange, CHANGE_COLUMNS, RECORD_COLUMNS,
};

#[cfg(test)]
pub(crate) async fn insert_record(
    tx: &mut Transaction<'_, Sqlite>,
    record: &DerivedRecord,
) -> Result<()> {
    sqlx::query(&format!(
        "INSERT INTO derived_records ({RECORD_COLUMNS}) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)"
    ))
    .bind(&record.id)
    .bind(&record.kind)
    .bind(&record.subject)
    .bind(&record.attribute)
    .bind(&record.claim_scope)
    .bind(&record.memory_scope)
    .bind(&record.polarity)
    .bind(&record.conditions)
    .bind(&record.target)
    .bind(&record.tier)
    .bind(&record.text)
    .bind(to_json(&record.qualifiers))
    .bind(to_json(&record.evidence))
    .bind(&record.status)
    .bind(record.version)
    .bind(&record.created_at)
    .bind(&record.updated_at)
    .bind(&record.issue)
    .execute(&mut **tx)
    .await?;
    rushdino_context::sync_derived_record_by_id_in(tx, &record.id, None).await?;
    Ok(())
}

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

pub(super) async fn record_in(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<DerivedRecord> {
    let row = sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE id=?1"
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("record {id}")))?;
    map_record(&row)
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
