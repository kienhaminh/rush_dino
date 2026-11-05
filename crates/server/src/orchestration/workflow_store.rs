//! Durable Workflow state, receipts and event history.
mod error;
mod events;
pub(crate) mod graph;

pub use error::StoreError;

use chrono::{DateTime, Utc};
use rushdino_common::time::{now_rfc3339_millis, rfc3339_millis as stamp};
use sqlx::SqlitePool;

/// Persistence boundary for Workflow state. Every method takes the authenticated owner explicitly.
#[derive(Clone)]
pub struct WorkflowStore {
    pool: SqlitePool,
}

impl WorkflowStore {
    pub(super) fn pool(&self) -> &SqlitePool {
        &self.pool
    }
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn parse_date(value: &str) -> Result<DateTime<Utc>, StoreError> {
    DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Utc))
        .map_err(|_| StoreError::Corrupt("deadline"))
}

fn decode<T: serde::de::DeserializeOwned>(
    raw: String,
    field: &'static str,
) -> Result<T, StoreError> {
    serde_json::from_str(&raw).map_err(|_| StoreError::Corrupt(field))
}
