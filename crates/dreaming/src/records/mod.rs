//! Journal and version-checked undo for maintenance and historical changes.
use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use sqlx::{sqlite::SqliteRow, Row};
use uuid::Uuid;

use rushdino_common::Result;

mod changelog;
mod maintenance;
mod queries;
mod store;
mod undo;

pub use changelog::{changelog, BrainChange};
pub(crate) use maintenance::tidy;
pub use queries::journal;
pub use undo::undo;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DreamChange {
    pub id: String,
    pub dream_id: String,
    pub operation: String,
    /// The item an earlier change edited in the retired derived store. A note kept from it has
    /// the same id.
    pub record_id: Option<String>,
    /// What the change replaced or related.
    pub inputs: Vec<String>,
    pub base_version: Option<i64>,
    pub text: Option<String>,
    pub detail: Value,
    pub evidence: Vec<String>,
    /// `applied`, `undone`, `dropped` or `logged`; changes from before the Dreamer applied
    /// everything itself may also read `approved`, `rejected` or `expired`.
    pub status: String,
    pub reason: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    /// `auto` for every change the Dreamer applied; `approval` only on changes from before.
    pub gate: Option<String>,
    /// Why an earlier change waited for approval.
    pub gate_reason: Option<String>,
    pub undone_at: Option<String>,
    /// The Pinned instruction a `pin_*` change edits, also its one `inputs` entry.
    pub pin_id: Option<String>,
}

/// The Pinned instruction operations: each names its pins in `inputs`, the first in `pin_id`.
pub(crate) const PIN_OPERATIONS: [&str; 3] = ["pin_rephrase", "pin_retire", "pin_delete"];

/// Why the operator undid a change.
pub const UNDO_REASONS: [&str; 3] = ["wrong", "unclear", "not_now"];

const CHANGE_COLUMNS: &str = "id,dream_id,operation,record_id,inputs_json,base_version,\
     text,detail_json,evidence_json,status,reason,created_at,decided_at,gate,gate_reason,undone_at,\
     decided_by,pin_id";

impl DreamChange {
    pub(crate) fn new(dream_id: &str, operation: &str, status: &str) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            dream_id: dream_id.to_owned(),
            operation: operation.to_owned(),
            record_id: None,
            inputs: Vec::new(),
            base_version: None,
            text: None,
            detail: Value::Object(Default::default()),
            evidence: Vec::new(),
            status: status.to_owned(),
            reason: None,
            created_at: Utc::now().to_rfc3339(),
            decided_at: None,
            gate: None,
            gate_reason: None,
            undone_at: None,
            pin_id: None,
        }
    }
}

fn to_json(values: &[String]) -> String {
    serde_json::to_string(values).unwrap_or_else(|_| "[]".to_owned())
}

fn from_json(row: &SqliteRow, column: &str) -> Result<Vec<String>> {
    let raw: String = row.try_get(column)?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

fn map_change(row: &SqliteRow) -> Result<DreamChange> {
    let detail: String = row.try_get("detail_json")?;
    Ok(DreamChange {
        id: row.try_get("id")?,
        dream_id: row.try_get("dream_id")?,
        operation: row.try_get("operation")?,
        record_id: row.try_get("record_id")?,
        inputs: from_json(row, "inputs_json")?,
        base_version: row.try_get("base_version")?,
        text: row.try_get("text")?,
        detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
        evidence: from_json(row, "evidence_json")?,
        status: shown_status(row)?,
        reason: row.try_get("reason")?,
        created_at: row.try_get("created_at")?,
        decided_at: row.try_get("decided_at")?,
        gate: row.try_get("gate")?,
        gate_reason: row.try_get("gate_reason")?,
        undone_at: row.try_get("undone_at")?,
        pin_id: row.try_get("pin_id")?,
    })
}

/// The stored status, or `undone` and `expired` for an undone change and a proposal that
/// expired unanswered.
fn shown_status(row: &SqliteRow) -> Result<String> {
    let status: String = row.try_get("status")?;
    let undone: Option<String> = row.try_get("undone_at")?;
    let decided_by: Option<String> = row.try_get("decided_by")?;
    Ok(if undone.is_some() {
        "undone".to_owned()
    } else if decided_by.as_deref() == Some("expiry") {
        "expired".to_owned()
    } else {
        status
    })
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
