//! Version 1 domain envelope; transport nonces are deliberately outside its identity.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateWorkCommand {
    pub schema_version: u32,
    pub command_id: String,
    pub work_id: String,
    pub expected_work_version: u64,
    #[serde(default)]
    pub expected_revision_id: Option<String>,
    pub request: String,
    #[serde(default)]
    pub objective: Option<String>,
    #[serde(default)]
    pub criteria: Vec<String>,
    pub workspace_profile_id: String,
    pub base_ref: String,
    pub scope_profile_id: String,
    pub budget_profile_id: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
}

/// Typed deserialization rejects duplicate/unknown keys instead of losing them in Value.
pub fn parse_create_work(bytes: &[u8]) -> Result<CreateWorkCommand, String> {
    if bytes.len() > 65_536 {
        return Err("Work envelope exceeds 64 KiB".into());
    }
    let command: CreateWorkCommand = serde_json::from_slice(bytes)
        .map_err(|_| "Invalid Work envelope: check fields, types and duplicate keys".to_owned())?;
    let valid_uuid = |id: &str| uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id);
    if !command
        .work_id
        .strip_prefix("work_")
        .is_some_and(valid_uuid)
        || !valid_uuid(&command.command_id)
    {
        return Err(
            "Use work_<canonical UUID> for workId and a canonical UUID for commandId".into(),
        );
    }
    if command.request.len() > 32_768
        || command.objective.as_ref().is_some_and(|s| s.len() > 8192)
        || command.criteria.len() > 128
        || command.criteria.iter().any(|s| s.len() > 4096)
        || command
            .conversation_id
            .as_ref()
            .is_some_and(|s| s.len() > 256)
        || command
            .expected_revision_id
            .as_ref()
            .is_some_and(|s| s.len() > 256)
    {
        return Err("Work requirement exceeds its size limit".into());
    }
    for id in [
        &command.workspace_profile_id,
        &command.scope_profile_id,
        &command.budget_profile_id,
    ] {
        if !super::validation::is_valid_id(id) {
            return Err("Invalid trusted profile identifier".into());
        }
    }
    if command.base_ref.is_empty()
        || command.base_ref.len() > 256
        || command.base_ref.contains(['\0', '\n', '\r'])
    {
        return Err("Invalid baseRef".into());
    }
    Ok(command)
}

/// Fixed typed field order and materialized defaults define canonicalization version 1.
/// Bind the operation and original expected versions; never bind transport authentication.
pub fn canonical_digest(command: &CreateWorkCommand) -> Result<String, serde_json::Error> {
    let mut hash = Sha256::new();
    hash.update(b"rushdino:canonical:v1:create_work\0");
    hash.update(serde_json::to_vec(command)?);
    Ok(hex::encode(hash.finalize()))
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
