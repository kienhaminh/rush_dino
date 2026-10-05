//! Error constructors the command modules share.
use std::fmt::Display;

use rushdino_common::commands::{CommandError, ErrorCode};
use serde_json::json;

/// Logs a persistence failure as `failed` and reports `unavailable`.
pub(crate) fn store_error(
    error: impl Display,
    failed: &'static str,
    unavailable: &'static str,
) -> CommandError {
    tracing::error!(%error, "{failed}");
    CommandError::new(ErrorCode::ExecutionFailed, unavailable)
}

/// `message`, with the id the caller named under `key`.
pub(crate) fn not_found(message: &'static str, key: &str, id: &str) -> CommandError {
    CommandError::new(ErrorCode::NotFound, message).with_details(json!({ key: id }))
}
