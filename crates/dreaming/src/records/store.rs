use chrono::Utc;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::{
    map_change, map_record, to_json, DerivedRecord, DreamChange, CHANGE_COLUMNS, RECORD_COLUMNS,
};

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

/// Adds `evidence` to a record without touching its text or version.
pub(crate) async fn attach(
    tx: &mut Transaction<'_, Sqlite>,
    record_id: &str,
    evidence: &[String],
) -> Result<()> {
    let current: String =
        sqlx::query_scalar("SELECT evidence_json FROM derived_records WHERE id=?1")
            .bind(record_id)
            .fetch_one(&mut **tx)
            .await?;
    let mut ids: Vec<String> = serde_json::from_str(&current).unwrap_or_default();
    for id in evidence {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    sqlx::query("UPDATE derived_records SET evidence_json=?2, updated_at=?3 WHERE id=?1")
        .bind(record_id)
        .bind(to_json(&ids))
        .bind(Utc::now().to_rfc3339())
        .execute(&mut **tx)
        .await?;
    rushdino_context::sync_derived_record_by_id_in(tx, record_id, None).await?;
    Ok(())
}

/// Ends the wait of a Guidance item and its `add`: proposed with the wording that passed its
/// comprehension test, or dropped for `reason`.
pub(crate) async fn settle_waiting(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
    text: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let record_status = if change.status == "proposed" {
        "proposed"
    } else {
        "dropped"
    };
    sqlx::query(
        "UPDATE derived_records SET status=?2, text=?3, updated_at=?4 \
         WHERE id=?1 AND status='waiting'",
    )
    .bind(&change.record_id)
    .bind(record_status)
    .bind(text)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    if let Some(record_id) = change.record_id.as_deref() {
        rushdino_context::sync_derived_record_by_id_in(tx, record_id, None).await?;
    }
    sqlx::query(
        "UPDATE dream_changes SET status=?2, text=?3, detail_json=?4, reason=?5, gate=?6, \
         gate_reason=?7 WHERE id=?1 AND status='waiting'",
    )
    .bind(&change.id)
    .bind(&change.status)
    .bind(text)
    .bind(change.detail.to_string())
    .bind(&change.reason)
    .bind(&change.gate)
    .bind(&change.gate_reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A comprehension case recorded for a particular bot's runtime model.
pub(crate) struct NewRegressionCase<'a> {
    pub record_id: &'a str,
    pub change_id: &'a str,
    pub episode: &'a str,
    pub applies: bool,
    pub model: &'a str,
    pub passed: bool,
    pub bot_id: &'a str,
}

pub(crate) async fn insert_case(
    tx: &mut Transaction<'_, Sqlite>,
    case: NewRegressionCase<'_>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_regression_cases \
         (id,record_id,change_id,episode,applies,model,created_at,passed,bot_id) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(case.record_id)
    .bind(case.change_id)
    .bind(case.episode)
    .bind(case.applies)
    .bind(case.model)
    .bind(Utc::now().to_rfc3339())
    .bind(case.passed)
    .bind(case.bot_id)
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
