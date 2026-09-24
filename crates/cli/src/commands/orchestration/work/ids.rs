use rushdino_common::{AppError, Result};
use uuid::Uuid;

pub(in crate::commands::orchestration) fn validate_work_id(id: &str) -> Result<&str> {
    let Some(uuid) = id.strip_prefix("work_") else {
        return Err(AppError::Validation("Invalid workId".into()));
    };
    if Uuid::parse_str(uuid).is_ok_and(|parsed| parsed.to_string() == uuid) {
        Ok(id)
    } else {
        Err(AppError::Validation("Invalid workId".into()))
    }
}

pub(super) fn validate_command_id(id: &str) -> Result<&str> {
    if Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == id) {
        Ok(id)
    } else {
        Err(AppError::Validation("Invalid commandId".into()))
    }
}
