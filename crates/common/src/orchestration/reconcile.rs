//! Reconciliation requests inspection of evidence, never an operator-supplied outcome.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconcileOperation {
    Reconcile,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcilePayload {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReconcileCommand {
    pub schema_version: u32,
    pub command_id: String,
    pub operation: ReconcileOperation,
    pub expected_work_version: u64,
    pub expected_revision_id: Option<String>,
    #[serde(default)]
    pub payload: ReconcilePayload,
}

pub fn parse_reconcile(bytes: &[u8]) -> Result<ReconcileCommand, String> {
    if bytes.len() > 65_536 {
        return Err("Reconcile envelope exceeds 64 KiB".into());
    }
    let command: ReconcileCommand = serde_json::from_slice(bytes)
        .map_err(|_| "Invalid reconcile envelope: check fields, types and duplicate keys")?;
    if !uuid::Uuid::parse_str(&command.command_id)
        .is_ok_and(|uuid| uuid.to_string() == command.command_id)
        || command.expected_work_version > i64::MAX as u64
        || command.expected_revision_id.as_ref().is_some_and(|id| {
            id.is_empty()
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        })
    {
        return Err("Invalid reconcile envelope identifier or version".into());
    }
    Ok(command)
}

#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod tests;
