use chrono::Utc;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};

use rushdino_common::{AppError, Result};

use crate::dreaming::checks;

use super::{
    store::{attach, change_in, insert_change, record_in},
    to_json, DerivedRecord, DreamChange, PIN_OPERATIONS,
};

/// Writes a dream's `change` and applies it at once.
pub(crate) async fn insert_applied(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
) -> Result<()> {
    insert_change(tx, change).await?;
    apply_auto(tx, &change.id).await
}

/// Applies a written change in the dream's transaction.
pub(crate) async fn apply_auto(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<()> {
    let change = change_in(tx, id).await?;
    apply_in(tx, &change).await?;
    sqlx::query(
        "UPDATE dream_changes SET status='applied', decided_at=?2, gate='auto', gate_reason=NULL \
         WHERE id=?1",
    )
    .bind(id)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Drops a change that could not apply, with `reason`.
pub(crate) async fn drop_change(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    reason: &str,
) -> Result<()> {
    sqlx::query("UPDATE dream_changes SET status='dropped', reason=?2 WHERE id=?1")
        .bind(id)
        .bind(reason)
        .execute(&mut **tx)
        .await?;
    // The records an unapplied add, merge or split wrote would otherwise stay proposed for good.
    let change = change_in(tx, id).await?;
    for record in created_by(&change) {
        sqlx::query(
            "UPDATE derived_records SET status='dropped', updated_at=?2 \
             WHERE id=?1 AND status='proposed'",
        )
        .bind(&record)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Writes `change` to its records and keeps what undo needs to restore them.
async fn apply_in(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<()> {
    if PIN_OPERATIONS.contains(&change.operation.as_str()) {
        return apply_pin(tx, change).await;
    }
    let record_id = change
        .record_id
        .clone()
        .ok_or_else(|| AppError::Conflict(format!("{} cannot be applied", change.operation)))?;
    let record = record_in(tx, &record_id).await?;
    if change.operation == "return" {
        if record.status != "retired" {
            return Err(AppError::Conflict(format!(
                "the record is {} since this proposal",
                record.status
            )));
        }
    } else if !matches!(record.status.as_str(), "waiting" | "proposed" | "active") {
        return Err(AppError::Conflict(format!(
            "the record is {} since this proposal",
            record.status
        )));
    }
    if matches!(
        change.operation.as_str(),
        "add" | "merge" | "split" | "rephrase" | "return"
    ) {
        ensure_deliverable(&record)?;
        for id in created_by(change).iter().filter(|id| **id != record_id) {
            ensure_deliverable(&record_in(tx, id).await?)?;
        }
    }
    let creates = matches!(change.operation.as_str(), "add" | "merge" | "split");
    if !creates && change.operation != "return" && record.status != "active" {
        return Err(AppError::Conflict(format!(
            "the record is {}; its own change applies first",
            record.status
        )));
    }
    if change
        .base_version
        .is_some_and(|base| base != record.version)
    {
        return Err(AppError::Conflict(format!(
            "the record is at version {} since this proposal",
            record.version
        )));
    }
    let mut replaced = Vec::new();
    for input in &change.inputs {
        let input_record = record_in(tx, input).await?;
        let proposed_on = change.detail["inputVersions"][input.as_str()].as_i64();
        if proposed_on.is_some_and(|version| version != input_record.version)
            || !matches!(
                input_record.status.as_str(),
                "waiting" | "proposed" | "active"
            )
        {
            return Err(AppError::Conflict(format!(
                "record {input} changed since this proposal"
            )));
        }
        if change.operation == "merge"
            && record.kind == "guidance"
            && (input_record.kind != "guidance" || input_record.target != record.target)
        {
            return Err(AppError::Conflict(
                "a Guidance merge requires the same target for every input".to_owned(),
            ));
        }
        replaced.push(input_record);
    }
    let created = created_by(change);
    let restore: Vec<DerivedRecord> = if creates {
        replaced.clone()
    } else {
        vec![record.clone()]
    };
    match change.operation.as_str() {
        "add" | "merge" | "split" => {
            set_record(tx, &record, "active", None, None, &change.id).await?;
            for part in created.iter().filter(|part| **part != record_id) {
                let part = record_in(tx, part).await?;
                set_record(tx, &part, "active", None, None, &change.id).await?;
            }
            // A new version, so an undo of the change that wrote an input sees it moved on.
            for input in &replaced {
                set_record(tx, input, "superseded", None, None, &change.id).await?;
            }
        }
        "rephrase" => {
            let text = change.text.as_deref().unwrap_or(&record.text);
            set_record(tx, &record, "active", Some(text), None, &change.id).await?;
            attach(tx, &record_id, &change.evidence).await?;
        }
        "retire" => set_record(tx, &record, "retired", None, None, &change.id).await?,
        // The text moves to this change; the row stays for what references it.
        "delete" => {
            set_record(tx, &record, "deleted", Some(""), None, &change.id).await?;
            sqlx::query("UPDATE dream_changes SET text=COALESCE(text, ?2) WHERE id=?1")
                .bind(&change.id)
                .bind(&record.text)
                .execute(&mut **tx)
                .await?;
        }
        "return" => {
            set_record(tx, &record, "active", None, None, &change.id).await?;
            attach(tx, &record_id, &change.evidence).await?;
        }
        "reclassify" => {
            let tier = change.detail["tier"].as_str().unwrap_or(&record.tier);
            set_record(tx, &record, &record.status, None, Some(tier), &change.id).await?;
        }
        other => return Err(AppError::Conflict(format!("{other} cannot be applied"))),
    }
    let mut versions = serde_json::Map::new();
    for id in created
        .iter()
        .chain(restore.iter().map(|record| &record.id))
    {
        versions.insert(id.clone(), Value::from(record_in(tx, id).await?.version));
    }
    let mut detail = change.detail.clone();
    if let Some(object) = detail.as_object_mut() {
        object.insert(
            "undo".to_owned(),
            json!({"created": created, "restore": restore, "versions": versions}),
        );
    }
    sqlx::query("UPDATE dream_changes SET detail_json=?2 WHERE id=?1")
        .bind(&change.id)
        .bind(detail.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Writes `pin_*` change `change` to its pin, when it is still active at the version it was
/// written on, and keeps its snapshot for undo.
async fn apply_pin(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<()> {
    use crate::pinned_instructions::{self as pins, PinEdit};
    let id = change
        .pin_id
        .as_deref()
        .filter(|id| change.inputs.len() == 1 && change.inputs[0] == *id)
        .ok_or_else(|| AppError::Conflict("a pin change names one pin".to_owned()))?;
    let before = pins::snapshot_in(tx, id).await?;
    let written_on = change.detail["pinVersions"][id].as_str();
    if !before.is_active() || written_on.is_some_and(|version| version != before.updated_at) {
        return Err(AppError::Conflict(format!(
            "pin {id} changed since this change"
        )));
    }
    let text = change.text.as_deref().unwrap_or_default();
    let edit = match change.operation.as_str() {
        "pin_rephrase" => PinEdit::Rephrase { text },
        "pin_retire" => PinEdit::Retire,
        "pin_delete" => PinEdit::Delete,
        other => return Err(AppError::Conflict(format!("{other} is no pin change"))),
    };
    pins::edit_in(tx, &before, edit).await?;
    let versions = json!({id: pins::snapshot_in(tx, id).await?.updated_at});
    let before = [before];
    sqlx::query(
        "UPDATE dream_changes SET detail_json=json_set(detail_json,'$.undo',json(?2)) WHERE id=?1",
    )
    .bind(&change.id)
    .bind(json!({"pins": before, "versions": versions}).to_string())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn ensure_deliverable(record: &DerivedRecord) -> Result<()> {
    if record.kind == "guidance" && !checks::guidance_target_supported(record.target.as_deref()) {
        return Err(AppError::Conflict(format!(
            "Guidance target {} is not supported for delivery in this scope",
            record.target.as_deref().unwrap_or("<missing>")
        )));
    }
    Ok(())
}

/// The records an `add`, `merge` or `split` creates.
fn created_by(change: &DreamChange) -> Vec<String> {
    if !matches!(change.operation.as_str(), "add" | "merge" | "split") {
        return Vec::new();
    }
    let mut created: Vec<String> = change.record_id.iter().cloned().collect();
    for part in change.detail["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !created.iter().any(|id| id == part) {
            created.push(part.to_owned());
        }
    }
    created
}

/// Moves `record` to its next version with `status`, and `text` or `tier` when they change.
async fn set_record(
    tx: &mut Transaction<'_, Sqlite>,
    record: &DerivedRecord,
    status: &str,
    text: Option<&str>,
    tier: Option<&str>,
    change_id: &str,
) -> Result<()> {
    let version = record.version + 1;
    let text = text.unwrap_or(&record.text);
    let now = Utc::now().to_rfc3339();
    let updated = sqlx::query(
        "UPDATE derived_records SET status=?2, text=?3, tier=?4, version=?5, updated_at=?6 \
         WHERE id=?1 AND version=?7",
    )
    .bind(&record.id)
    .bind(status)
    .bind(text)
    .bind(tier.unwrap_or(&record.tier))
    .bind(version)
    .bind(&now)
    .bind(record.version)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::Conflict(format!("record {} changed", record.id)));
    }
    let evidence: String =
        sqlx::query_scalar("SELECT evidence_json FROM derived_records WHERE id=?1")
            .bind(&record.id)
            .fetch_one(&mut **tx)
            .await?;
    sqlx::query(
        "INSERT INTO derived_record_versions \
         (record_id,version,text,qualifiers_json,evidence_json,change_id,created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )
    .bind(&record.id)
    .bind(version)
    .bind(text)
    .bind(to_json(&record.qualifiers))
    .bind(evidence)
    .bind(change_id)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
