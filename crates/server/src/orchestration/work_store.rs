//! Durable Work state, receipts, event history and budget reservations.
mod budget_accounting;
mod budget_settlement;
mod error;
mod events;
pub(crate) mod graph;
mod ledger;
mod types;

pub use error::StoreError;
pub use types::{BudgetReservation, NoLaunchProof, ReservationRequest, ReservationSettlement};

use sqlx::SqlitePool;

/// Persistence boundary for workflow Work. Every method takes the authenticated owner explicitly.
#[derive(Clone)]
pub struct WorkStore {
    pool: SqlitePool,
}

impl WorkStore {
    pub(super) fn pool(&self) -> &SqlitePool {
        &self.pool
    }
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Conservative budget totals for a Work, as persisted in its ledger.
    #[cfg(test)]
    pub(crate) async fn budget_summary(
        &self,
        owner: &str,
        work_id: &str,
    ) -> Result<serde_json::Value, StoreError> {
        let mut tx = self.pool.begin().await?;
        let raw: String = sqlx::query_scalar(
            "SELECT budget_limits_json FROM orchestration_works WHERE owner_id = ? AND work_id = ?",
        )
        .bind(owner)
        .bind(work_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        let budget: rushdino_common::PilotBudget = decode(raw, "budget snapshot")?;
        budget_accounting::summary_tx(&mut tx, owner, work_id, &budget).await
    }
}

fn decode<T: serde::de::DeserializeOwned>(
    raw: String,
    field: &'static str,
) -> Result<T, StoreError> {
    serde_json::from_str(&raw).map_err(|_| StoreError::Corrupt(field))
}

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

fn stamp(value: chrono::DateTime<chrono::Utc>) -> String {
    value.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
