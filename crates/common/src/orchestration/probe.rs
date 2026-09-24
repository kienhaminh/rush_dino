//! Typed, bounded contracts for setup probes and resume commands.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{ProbeClass, ProbeTask};

const MAX_ENVELOPE_BYTES: usize = 65_536;
const MAX_ID_BYTES: usize = 256;
const MAX_MODEL_BYTES: usize = 256;

/// Idempotent probe input. `work_id: None` is reserved for setup probes whose
/// accounting is charged to the configured setup budget.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProbeCommand {
    pub schema_version: u32,
    pub command_id: String,
    #[serde(default)]
    pub work_id: Option<String>,
    pub expected_work_version: u64,
    #[serde(default)]
    pub expected_revision_id: Option<String>,
    pub context_fingerprint: String,
    pub task: ProbeTask,
    pub class: ProbeClass,
    #[serde(default)]
    pub requested_model: Option<String>,
}

/// Command endpoint operation supported by this envelope.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResumeOperation {
    Resume,
}

/// Resume-specific payload. An omitted task selects the planner role.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResumePayload {
    #[serde(default)]
    pub preferred_connection_id: Option<String>,
    #[serde(default = "default_probe_task")]
    pub task: ProbeTask,
}

const fn default_probe_task() -> ProbeTask {
    ProbeTask::Planner
}

/// Public `/works/:id/commands` resume envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResumeCommand {
    pub schema_version: u32,
    pub command_id: String,
    pub operation: ResumeOperation,
    pub expected_work_version: u64,
    #[serde(default)]
    pub expected_revision_id: Option<String>,
    pub payload: ResumePayload,
}

/// A strict fake-executor reply. It deliberately has no path, argv, or
/// environment fields so untrusted output cannot become process configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProbeReply {
    pub protocol_version: u32,
    pub outcome: ProbeOutcome,
    #[serde(default)]
    pub effective_model: Option<FixtureModel>,
    #[serde(default)]
    pub actual_tokens: Option<u64>,
    #[serde(default)]
    pub actual_cost_usd: Option<f64>,
    #[serde(default)]
    pub capabilities: Vec<ProbeCapability>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProbeOutcome {
    Supported,
    Refuted,
    AuthRequired,
    Blocked,
    Unknown,
}

/// The fixture protocol exposes one synthetic model and cannot claim a vendor
/// model name as observed evidence.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum FixtureModel {
    #[serde(rename = "fixture-model")]
    Fixture,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ProbeCapability {
    Planning,
    CodeWrite,
    Test,
    Review,
    Scope,
    Lifecycle,
}

/// Parse a typed probe request, rejecting duplicate or unknown fields and
/// returning only sanitized errors.
pub fn parse_probe(bytes: &[u8]) -> Result<ProbeCommand, String> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err("Probe envelope exceeds 64 KiB".into());
    }
    let command: ProbeCommand = serde_json::from_slice(bytes)
        .map_err(|_| "Invalid probe envelope: check fields, types and duplicate keys".to_owned())?;
    if !is_canonical_uuid(&command.command_id)
        || command.work_id.as_deref().is_some_and(|id| !is_safe_id(id))
        || command
            .expected_revision_id
            .as_deref()
            .is_some_and(|id| !is_safe_id(id))
        || !is_fingerprint(&command.context_fingerprint)
        || command
            .requested_model
            .as_deref()
            .is_some_and(|model| !is_safe_model(model))
    {
        return Err("Invalid probe envelope identifier or context fingerprint".into());
    }
    Ok(command)
}

/// Parse a typed resume request using the public command endpoint shape.
pub fn parse_resume(bytes: &[u8]) -> Result<ResumeCommand, String> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err("Resume envelope exceeds 64 KiB".into());
    }
    let command: ResumeCommand = serde_json::from_slice(bytes).map_err(|_| {
        "Invalid resume envelope: check fields, types and duplicate keys".to_owned()
    })?;
    if !is_canonical_uuid(&command.command_id)
        || command
            .expected_revision_id
            .as_deref()
            .is_some_and(|id| !is_safe_id(id))
        || command
            .payload
            .preferred_connection_id
            .as_deref()
            .is_some_and(|id| !is_safe_id(id))
    {
        return Err("Invalid resume envelope identifier".into());
    }
    Ok(command)
}

/// Parse an external fixture's bounded protocol response.
pub fn parse_probe_reply(bytes: &[u8]) -> Result<ProbeReply, String> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err("Probe reply exceeds 64 KiB".into());
    }
    let reply: ProbeReply = serde_json::from_slice(bytes)
        .map_err(|_| "Invalid probe reply: check fields, types and duplicate keys".to_owned())?;
    if reply.protocol_version != 1
        || reply
            .actual_tokens
            .is_some_and(|tokens| tokens > i64::MAX as u64)
        || reply
            .actual_cost_usd
            .is_some_and(|cost| !cost.is_finite() || cost < 0.0)
    {
        return Err("Invalid probe reply values".into());
    }
    Ok(reply)
}

/// Hash a typed, field-ordered command under an operation-specific domain.
/// Struct field order and serde materialized defaults define its identity.
pub fn command_digest<T: Serialize + ?Sized>(
    operation: &str,
    command: &T,
) -> Result<String, serde_json::Error> {
    let mut hash = Sha256::new();
    hash.update(b"rushdino:canonical:v1:");
    hash.update(operation.as_bytes());
    hash.update(b"\0");
    hash.update(serde_json::to_vec(command)?);
    Ok(hex::encode(hash.finalize()))
}

fn is_canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|uuid| uuid.to_string() == value)
}

fn is_safe_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

fn is_fingerprint(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_safe_model(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_MODEL_BYTES || value.starts_with(['/', '\\']) {
        return false;
    }
    let mut previous_separator = false;
    for part in value.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        for byte in part.bytes() {
            if !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':')) {
                return false;
            }
            if byte == b'.' && previous_separator {
                return false;
            }
            previous_separator = byte == b'.';
        }
        previous_separator = false;
    }
    true
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;
