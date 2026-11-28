//! Derived records and the journal of dream changes (ADR 0035). The Dreamer applies every
//! change by itself, against the version it was written on, so a record that changed since is
//! never overwritten; each applied change keeps what an operator undo needs to restore it.
use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use sqlx::{sqlite::SqliteRow, Row};
use uuid::Uuid;

use rushdino_common::Result;

use super::DreamScope;

mod apply;
mod changelog;
mod queries;
mod store;
mod undo;

pub use changelog::{changelog, BrainChange};
pub use queries::{cases, journal, list};
pub use undo::undo;

pub(crate) use apply::{apply_auto, drop_change, insert_applied};
pub(crate) use queries::{
    active_guidance, agent_guidance_section, current, edit_key, global_guidance_section,
    guidance_section, pending_edits, retired_of_issue, search_memory, stale_regressions,
    unfinished_edits, waiting_add, EditKey,
};
pub(crate) use store::{attach, insert_case, insert_change, insert_record, settle_waiting};
pub(crate) use undo::{
    admission, blocked_evidence, canonical_attribute, rejection_of, revert, turned_down_edit,
    ADMISSION, LAST_ADMISSION,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedRecord {
    pub id: String,
    pub scope: String,
    /// `memory` or `guidance`.
    pub kind: String,
    pub subject: String,
    pub attribute: String,
    pub claim_scope: String,
    pub polarity: String,
    pub conditions: String,
    pub target: Option<String>,
    /// The recurring problem a Guidance item addresses.
    pub issue: Option<String>,
    pub tier: String,
    pub text: String,
    pub qualifiers: Vec<String>,
    /// Ids of the Observations the record rests on.
    pub evidence: Vec<String>,
    pub status: String,
    /// 0 until the record is first applied.
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DreamChange {
    pub id: String,
    pub dream_id: String,
    pub scope: String,
    pub operation: String,
    pub record_id: Option<String>,
    /// Records the change replaces or relates, for `merge`, `split` and `flag_conflict`.
    pub inputs: Vec<String>,
    /// The record version the change edits; applying requires it to be current.
    pub base_version: Option<i64>,
    pub text: Option<String>,
    pub detail: Value,
    pub evidence: Vec<String>,
    /// `waiting` (Guidance held for a second episode before its comprehension test),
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

/// A comprehension case of a Guidance item, from its test or a rerun under a later model.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegressionCase {
    pub change_id: String,
    /// The request shown to the runtime model.
    pub episode: String,
    /// Whether the item applies to it.
    pub applies: bool,
    /// The runtime model that read it.
    pub model: String,
    /// Whether that model predicted `applies`.
    pub passed: bool,
    pub created_at: String,
}

/// Why the operator undid a change.
pub const UNDO_REASONS: [&str; 3] = ["wrong", "unclear", "not_now"];

const RECORD_COLUMNS: &str = "id,scope,kind,subject,attribute,claim_scope,polarity,conditions,\
     target,tier,text,qualifiers_json,evidence_json,status,version,created_at,updated_at,issue";
const CHANGE_COLUMNS: &str = "id,dream_id,scope,operation,record_id,inputs_json,base_version,\
     text,detail_json,evidence_json,status,reason,created_at,decided_at,gate,gate_reason,undone_at,\
     decided_by,pin_id";

impl DreamChange {
    pub(crate) fn new(dream_id: &str, scope: &DreamScope, operation: &str, status: &str) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            dream_id: dream_id.to_owned(),
            scope: scope.as_str().to_owned(),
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

fn map_record(row: &SqliteRow) -> Result<DerivedRecord> {
    Ok(DerivedRecord {
        id: row.try_get("id")?,
        scope: row.try_get("scope")?,
        kind: row.try_get("kind")?,
        subject: row.try_get("subject")?,
        attribute: row.try_get("attribute")?,
        claim_scope: row.try_get("claim_scope")?,
        polarity: row.try_get("polarity")?,
        conditions: row.try_get("conditions")?,
        target: row.try_get("target")?,
        issue: row.try_get("issue")?,
        tier: row.try_get("tier")?,
        text: row.try_get("text")?,
        qualifiers: from_json(row, "qualifiers_json")?,
        evidence: from_json(row, "evidence_json")?,
        status: row.try_get("status")?,
        version: row.try_get("version")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn map_change(row: &SqliteRow) -> Result<DreamChange> {
    let detail: String = row.try_get("detail_json")?;
    Ok(DreamChange {
        id: row.try_get("id")?,
        dream_id: row.try_get("dream_id")?,
        scope: row.try_get("scope")?,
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
