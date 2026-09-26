//! Durable Plan state, receipts, event history and budget reservations.
mod budget_accounting;
mod budget_settlement;
mod error;
mod events;
pub(crate) mod graph;
mod ledger;
mod types;

pub use error::StoreError;
pub use types::{BudgetReservation, NoLaunchProof, ReservationRequest, ReservationSettlement};

use rushdino_agent::spend::SpendLedger;
use sqlx::SqlitePool;
use std::sync::Arc;

/// Persistence boundary for plan Plan. Every method takes the authenticated owner explicitly.
#[derive(Clone)]
pub struct PlanStore {
    pool: SqlitePool,
    spend: Option<Arc<SpendLedger>>,
}

impl PlanStore {
    pub(super) fn pool(&self) -> &SqlitePool {
        &self.pool
    }
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool, spend: None }
    }

    pub fn with_spend(mut self, spend: Arc<SpendLedger>) -> Self {
        self.spend = Some(spend);
        self
    }

    /// Conservative budget totals for a Plan, as persisted in its ledger.
    #[cfg(test)]
    pub(crate) async fn budget_summary(
        &self,
        owner: &str,
        plan_id: &str,
    ) -> Result<serde_json::Value, StoreError> {
        let mut tx = self.pool.begin().await?;
        let raw: String = sqlx::query_scalar(
            "SELECT budget_limits_json FROM works WHERE owner_id = ? AND work_id = ?",
        )
        .bind(owner)
        .bind(plan_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        let budget: rushdino_common::PilotBudget = decode(raw, "budget snapshot")?;
        budget_accounting::summary_tx(&mut tx, owner, plan_id, &budget).await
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
