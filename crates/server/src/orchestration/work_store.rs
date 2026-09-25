//! Durable Work admission, receipts, event history and budget reservations.
mod admission;
pub(in crate::orchestration) mod archive_recovery;
mod budget_accounting;
mod budget_settlement;
mod cancellation;
mod coding_admission;
mod coding_queries;
mod coding_results;
mod command;
mod error;
mod events;
pub(crate) mod graph;
mod invocation_admission;
mod invocation_results;
mod ledger;
mod planning_admission;
mod planning_input;
mod planning_queries;
mod planning_results;
mod probe_setup;
mod queries;
mod reconciliation;
mod resume;
mod types;

#[cfg(test)]
#[path = "work_store/tests.rs"]
mod tests;

pub(super) use coding_admission::{CodingAdmission, CodingLaunch};
pub use error::StoreError;
pub(super) use invocation_admission::ProbeAdmission;
pub(super) use planning_admission::PlanningLaunch;
pub(super) use planning_results::{PlannerUsage, PlanningVerdict};
pub(super) use resume::ResumeBinding;
pub use types::{BudgetReservation, NoLaunchProof, ReservationRequest, ReservationSettlement};

use rushdino_common::{CreateWorkCommand, PilotBudget};
use serde_json::Value;
use sqlx::SqlitePool;

/// Persistence boundary for pilot Work. Every method takes the authenticated owner explicitly.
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

    /// Return the exact prior result for this owner's command, marking it as a replay.
    /// A digest mismatch is a typed conflict; another owner's row is never consulted.
    pub async fn lookup_replay(
        &self,
        owner: &str,
        work_id: &str,
        command_id: &str,
        digest: &str,
    ) -> Result<Option<Value>, StoreError> {
        queries::lookup_replay(&self.pool, owner, work_id, command_id, digest).await
    }

    /// Atomically writes the initial Work, accepted command receipt and admission event.
    pub async fn create_work(
        &self,
        owner: &str,
        command: &CreateWorkCommand,
        digest: &str,
        admitted_snapshot: &Value,
        budget: &PilotBudget,
        base_commit: &str,
    ) -> Result<Value, StoreError> {
        admission::create_work(
            &self.pool,
            owner,
            command,
            digest,
            admitted_snapshot,
            budget,
            base_commit,
        )
        .await
    }

    /// Read a durable receipt using owner-scoped authorization.
    pub async fn get_receipt(
        &self,
        owner: &str,
        work_id: &str,
        command_id: &str,
    ) -> Result<Option<Value>, StoreError> {
        queries::get_receipt(&self.pool, owner, work_id, command_id).await
    }

    /// Owner-authorized initial/current Work snapshot and persisted budget summary.
    pub async fn get_work(&self, owner: &str, work_id: &str) -> Result<Option<Value>, StoreError> {
        queries::get_work(&self.pool, owner, work_id).await
    }

    /// Expires an eligible waiting Work after the active dispatcher has confirmed ownership.
    pub async fn expire_waiting_work(&self, owner: &str, work_id: &str) -> Result<(), StoreError> {
        queries::expire_waiting_work(&self.pool, owner, work_id).await
    }

    /// Returns a bounded ordered event page; an unauthorized or absent Work is hidden as None.
    pub async fn list_events(
        &self,
        owner: &str,
        work_id: &str,
        after_cursor: u64,
        limit: u32,
    ) -> Result<Option<Value>, StoreError> {
        queries::list_events(&self.pool, owner, work_id, after_cursor, limit).await
    }

    /// Reserves attempt and resource ceilings atomically before an execution intent is written.
    pub async fn reserve(
        &self,
        owner: &str,
        work_id: &str,
        request: &ReservationRequest,
    ) -> Result<BudgetReservation, StoreError> {
        ledger::reserve(&self.pool, owner, work_id, request).await
    }

    /// Settles once completion/no-launch evidence is known; unknown effects keep their holds.
    pub async fn settle(
        &self,
        owner: &str,
        work_id: &str,
        reservation_id: &str,
        settlement: ReservationSettlement,
    ) -> Result<BudgetReservation, StoreError> {
        ledger::settle(&self.pool, owner, work_id, reservation_id, settlement).await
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
