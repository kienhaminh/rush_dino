//! Shared HTTP query parameters, deletion acknowledgements, and cursor encoding for thin routes.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, Result};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LimitQuery {
    pub limit: Option<i64>,
}

/// Request body schema for action endpoints that accept an empty JSON object `{}` (or no body).
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyBody {}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeleteAck {
    pub deleted: bool,
    pub id: String,
}

impl DeleteAck {
    pub(crate) fn new(id: impl Into<String>) -> Self {
        Self {
            deleted: true,
            id: id.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct TimestampCursor {
    pub created_at: String,
    pub id: String,
}

impl TimestampCursor {
    pub(crate) fn encode(&self) -> String {
        URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(self).expect("timestamp cursor is JSON serializable"))
    }

    pub(crate) fn decode(raw: &str, label: &str) -> Result<Self> {
        let invalid = || AppError::Validation(format!("{label} cursor is malformed"));
        if raw.is_empty() || raw.len() > 1024 {
            return Err(invalid());
        }
        let cursor: Self = URL_SAFE_NO_PAD
            .decode(raw)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or_else(invalid)?;
        if cursor.created_at.trim().is_empty()
            || cursor.id.trim().is_empty()
            || cursor.created_at.len() > 256
            || cursor.id.len() > 256
            || chrono::DateTime::parse_from_rfc3339(&cursor.created_at).is_err()
        {
            return Err(invalid());
        }
        Ok(cursor)
    }
}
