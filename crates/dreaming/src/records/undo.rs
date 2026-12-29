use chrono::Utc;
use serde_json::Value;
use sqlx::{Sqlite, SqlitePool, Transaction};

use rushdino_common::{AppError, Result};

use super::{
    store::{change_in, record_in},
    to_json, DerivedRecord, DreamChange, PIN_OPERATIONS, UNDO_REASONS,
};

/// Returns the pin of applied `pin_*` change `change` to what it was before it.
async fn undo_pin(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<()> {
    use rushdino_agent::pinned_instructions::{self as pins, PinSnapshot};
    let undo = &change.detail["undo"];
    let before: Vec<PinSnapshot> = serde_json::from_value(undo["pins"].clone())
        .map_err(|_| AppError::Conflict("this change keeps nothing to undo".to_owned()))?;
    for pin in &before {
        let version = undo["versions"][pin.id.as_str()]
            .as_str()
            .unwrap_or_default();
        pins::restore_in(tx, pin, version).await?;
    }
    Ok(())
}

/// Undoes applied change `id` for `reason`: its records return to what they were before it,
/// as new versions, and its claim key waits for new support before it is proposed again.
/// Refuses when a record changed since, so later work is never overwritten.
pub async fn undo(pool: &SqlitePool, id: &str, reason: &str) -> Result<DreamChange> {
    valid_reason(reason)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    undo_in(&mut tx, id, reason).await?;
    let undone = change_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(undone)
}

async fn undo_in(tx: &mut Transaction<'_, Sqlite>, id: &str, reason: &str) -> Result<()> {
    let change = change_in(tx, id).await?;
    // A retried maintenance undo is a no-op, even after subsequent user edits.
    if change.undone_at.is_some() && change.detail.get("maintenance").is_some() {
        return Ok(());
    }
    if !matches!(change.status.as_str(), "applied" | "approved") {
        return Err(AppError::Conflict(format!(
            "this change is {}, not an applied change",
            change.status
        )));
    }
    if change.undone_at.is_some() {
        return Err(AppError::Conflict(
            "this change is already undone".to_owned(),
        ));
    }
    if change.operation == "near_collision" {
        return Err(AppError::Conflict(
            "a near_collision entry cannot be undone directly; undo its retireChangeId instead"
                .to_owned(),
        ));
    }
    if change.detail.get("maintenance").is_some() {
        super::maintenance::restore(tx, &change).await?;
    } else if PIN_OPERATIONS.contains(&change.operation.as_str()) {
        undo_pin(tx, &change).await?;
    } else if change.operation == "attach" {
        detach(
            tx,
            change.record_id.as_deref().unwrap_or_default(),
            &change.evidence,
        )
        .await?;
    } else {
        let undo = &change.detail["undo"];
        for (record, version) in undo["versions"].as_object().into_iter().flatten() {
            let current = record_in(tx, record).await?;
            if version.as_i64() != Some(current.version) {
                return Err(AppError::Conflict(format!(
                    "record {record} changed since this change; undo would overwrite it"
                )));
            }
        }
        for created in undo["created"].as_array().into_iter().flatten() {
            let current = record_in(tx, created.as_str().unwrap_or_default()).await?;
            restore(tx, &current, "rejected", &current, id).await?;
        }
        for before in undo["restore"].as_array().into_iter().flatten() {
            let before = record_from_json(before)?;
            let current = record_in(tx, &before.id).await?;
            restore(tx, &current, &before.status, &before, id).await?;
        }
    }
    sqlx::query("UPDATE dream_changes SET undone_at=?2, reason=?3 WHERE id=?1")
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .bind(reason)
        .execute(&mut **tx)
        .await?;
    if change.operation == "retire" {
        if let Some(collision_id) = change.detail["collisionChangeId"].as_str() {
            sqlx::query(
                "UPDATE dream_changes \
                 SET status = 'logged', decided_at = NULL, decided_by = NULL \
                 WHERE id = ?1 AND operation = 'near_collision' AND status = 'approved' \
                   AND EXISTS (SELECT 1 FROM derived_records WHERE id = dream_changes.record_id AND status IN ('active', 'waiting')) \
                   AND EXISTS (SELECT 1 FROM derived_records WHERE id = json_extract(dream_changes.inputs_json, '$[0]') AND status IN ('active', 'waiting'))",
            )
            .bind(collision_id)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

fn record_from_json(value: &Value) -> Result<DerivedRecord> {
    let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
    let list = |name: &str| -> Vec<String> {
        value[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    if value["id"].as_str().is_none() {
        return Err(AppError::Conflict(
            "this change keeps nothing to undo".to_owned(),
        ));
    }
    Ok(DerivedRecord {
        id: field("id"),
        kind: field("kind"),
        subject: field("subject"),
        attribute: field("attribute"),
        claim_scope: field("claimScope"),
        memory_scope: value["memoryScope"]
            .as_str()
            .filter(|scope| !scope.is_empty())
            .unwrap_or(rushdino_agent::memory_scope::GENERAL)
            .to_owned(),
        polarity: field("polarity"),
        conditions: field("conditions"),
        target: value["target"].as_str().map(str::to_owned),
        issue: value["issue"].as_str().map(str::to_owned),
        tier: field("tier"),
        text: field("text"),
        qualifiers: list("qualifiers"),
        evidence: list("evidence"),
        status: field("status"),
        version: value["version"].as_i64().unwrap_or_default(),
        created_at: field("createdAt"),
        updated_at: field("updatedAt"),
    })
}

/// Writes `current`'s next version with `before`'s text, tier, qualifiers and evidence.
pub(super) async fn restore(
    tx: &mut Transaction<'_, Sqlite>,
    current: &DerivedRecord,
    status: &str,
    before: &DerivedRecord,
    change_id: &str,
) -> Result<()> {
    let version = current.version + 1;
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE derived_records SET status=?2, text=?3, tier=?4, qualifiers_json=?5, \
         evidence_json=?6, version=?7, updated_at=?8 WHERE id=?1 AND version=?9",
    )
    .bind(&current.id)
    .bind(status)
    .bind(&before.text)
    .bind(&before.tier)
    .bind(to_json(&before.qualifiers))
    .bind(to_json(&before.evidence))
    .bind(version)
    .bind(&now)
    .bind(current.version)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO derived_record_versions \
         (record_id,version,text,qualifiers_json,evidence_json,change_id,created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )
    .bind(&current.id)
    .bind(version)
    .bind(&before.text)
    .bind(to_json(&before.qualifiers))
    .bind(to_json(&before.evidence))
    .bind(change_id)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    rushdino_context::sync_derived_record_by_id_in(tx, &current.id, None).await?;
    Ok(())
}

/// Removes `evidence` an attach added.
async fn detach(
    tx: &mut Transaction<'_, Sqlite>,
    record_id: &str,
    evidence: &[String],
) -> Result<()> {
    let record = record_in(tx, record_id).await?;
    let kept: Vec<String> = record
        .evidence
        .into_iter()
        .filter(|id| !evidence.contains(id))
        .collect();
    sqlx::query("UPDATE derived_records SET evidence_json=?2, updated_at=?3 WHERE id=?1")
        .bind(record_id)
        .bind(to_json(&kept))
        .bind(Utc::now().to_rfc3339())
        .execute(&mut **tx)
        .await?;
    rushdino_context::sync_derived_record_by_id_in(tx, record_id, None).await?;
    Ok(())
}

fn valid_reason(reason: &str) -> Result<()> {
    if UNDO_REASONS.contains(&reason) {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "an undo reason is one of {}",
            UNDO_REASONS.join(", ")
        )))
    }
}
