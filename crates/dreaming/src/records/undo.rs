use chrono::Utc;
use sqlx::{Sqlite, SqlitePool, Transaction};

use rushdino_common::{AppError, Result};

use super::{store::change_in, DreamChange, PIN_OPERATIONS, UNDO_REASONS};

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

/// Undoes applied change `id` for `reason`: its note, chat memory or pin returns to what it was
/// before. Refuses when it changed since, so later work is never overwritten.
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
    if change.detail.get("maintenance").is_some() {
        super::maintenance::restore(tx, &change).await?;
    } else if PIN_OPERATIONS.contains(&change.operation.as_str()) {
        undo_pin(tx, &change).await?;
    } else {
        return Err(AppError::Conflict(
            "this change belongs to an earlier kind of memory and is kept as history only"
                .to_owned(),
        ));
    }
    sqlx::query("UPDATE dream_changes SET undone_at=?2, reason=?3 WHERE id=?1")
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .bind(reason)
        .execute(&mut **tx)
        .await?;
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
