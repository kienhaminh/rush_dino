//! Work-wide cancel envelope. Cancel deliberately carries no expected Work version:
//! it targets the current Work across generations and CASes inside the authority.

use serde::{Deserialize, Serialize};

const MAX_ENVELOPE_BYTES: usize = 65_536;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CancelOperation {
    Cancel,
}

/// Cancel carries no options in schema version 1.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CancelPayload {}

/// Public `/works/:id/commands` cancel envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelCommand {
    pub schema_version: u32,
    pub command_id: String,
    pub operation: CancelOperation,
    #[serde(default)]
    pub payload: CancelPayload,
}

/// Read only the `operation` discriminator so each operation keeps a strict typed parse.
pub fn command_operation(bytes: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Peek {
        operation: String,
    }
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return None;
    }
    serde_json::from_slice::<Peek>(bytes)
        .ok()
        .map(|peek| peek.operation)
}

/// Parse a typed cancel request, rejecting duplicate or unknown fields.
pub fn parse_cancel(bytes: &[u8]) -> Result<CancelCommand, String> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err("Cancel envelope exceeds 64 KiB".into());
    }
    let command: CancelCommand = serde_json::from_slice(bytes).map_err(|_| {
        "Invalid cancel envelope: check fields, types and duplicate keys".to_owned()
    })?;
    if !uuid::Uuid::parse_str(&command.command_id)
        .is_ok_and(|uuid| uuid.to_string() == command.command_id)
    {
        return Err("Invalid cancel envelope identifier".into());
    }
    Ok(command)
}

#[cfg(test)]
#[path = "cancel_tests.rs"]
mod tests;
