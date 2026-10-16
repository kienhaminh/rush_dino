//! Durable Workflow state, receipts, event history and budget reservations.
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
use rushdino_common::time::{now_rfc3339_millis, rfc3339_millis as stamp};
use serde_json::json;
use sqlx::{Row, SqlitePool};
use std::sync::Arc;

/// Persistence boundary for Workflow state. Every method takes the authenticated owner explicitly.
#[derive(Clone)]
pub struct WorkflowStore {
    pool: SqlitePool,
    spend: Option<Arc<SpendLedger>>,
}

impl WorkflowStore {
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

    /// Hides an idle or settled Workflow while retaining its durable audit and spend history.
    pub(crate) async fn graph_delete(
        &self,
        owner: &str,
        workflow_id: &str,
        expected_version: u64,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT state,reason,work_version FROM works \
             WHERE owner_id=? AND work_id=? AND reason <> 'deleted'",
        )
        .bind(owner)
        .bind(workflow_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;

        let version = u64::try_from(row.get::<i64, _>("work_version"))
            .map_err(|_| StoreError::Corrupt("workflow version"))?;
        if version != expected_version {
            return Err(StoreError::conflict("version_conflict"));
        }

        // Only batch 0 is recorded on its phase; later script batches are audit too.
        let task_phase: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM task_phases WHERE owner_id=? AND workflow_id=? \
                 UNION ALL \
                 SELECT 1 FROM task_script_batches WHERE owner_id=? AND workflow_id=?)",
        )
        .bind(owner)
        .bind(workflow_id)
        .bind(owner)
        .bind(workflow_id)
        .fetch_one(&mut *tx)
        .await?;
        if task_phase {
            return Err(StoreError::conflict("task_phase_audit_required"));
        }

        let has_active_work: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM workflow_attempts \
                 WHERE owner_id=? AND work_id=? AND status IN ('running','unknown') \
                 UNION ALL \
                 SELECT 1 FROM work_budget_ledger \
                 WHERE owner_id=? AND work_id=? AND status IN ('reserved','unknown'))",
        )
        .bind(owner)
        .bind(workflow_id)
        .bind(owner)
        .bind(workflow_id)
        .fetch_one(&mut *tx)
        .await?;
        if has_active_work {
            return Err(StoreError::conflict("attempts_still_active"));
        }

        let state: String = row.get("state");
        let reason: String = row.get("reason");
        let deletable = (state == "queued" && reason == "draft")
            || matches!(state.as_str(), "completed" | "failed" | "cancelled");
        if !deletable {
            return Err(StoreError::conflict("workflow_not_deletable"));
        }

        let at = now_rfc3339_millis();
        let next_state = if state == "queued" {
            "cancelled"
        } else {
            &state
        };
        let changed = sqlx::query(
            "UPDATE works SET state=?,reason='deleted' \
             WHERE owner_id=? AND work_id=? AND work_version=? AND reason <> 'deleted'",
        )
        .bind(next_state)
        .bind(owner)
        .bind(workflow_id)
        .bind(
            i64::try_from(expected_version)
                .map_err(|_| StoreError::conflict("version_conflict"))?,
        )
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(StoreError::conflict("version_conflict"));
        }
        sqlx::query("DELETE FROM project_workflows WHERE work_id=?")
            .bind(workflow_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM work_project_context WHERE work_id=?")
            .bind(workflow_id)
            .execute(&mut *tx)
            .await?;
        events::bump_workflow(
            &mut tx,
            owner,
            workflow_id,
            "workflow_deleted",
            &json!({"previousState": state, "previousReason": reason}),
            &at,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Conservative budget totals for a Workflow, as persisted in its ledger.
    #[cfg(test)]
    pub(crate) async fn budget_summary(
        &self,
        owner: &str,
        workflow_id: &str,
    ) -> Result<serde_json::Value, StoreError> {
        let mut tx = self.pool.begin().await?;
        let raw: String = sqlx::query_scalar(
            "SELECT budget_limits_json FROM works WHERE owner_id = ? AND work_id = ?",
        )
        .bind(owner)
        .bind(workflow_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        let budget: rushdino_common::PilotBudget = decode(raw, "budget snapshot")?;
        budget_accounting::summary_tx(&mut tx, owner, workflow_id, &budget).await
    }
}

fn decode<T: serde::de::DeserializeOwned>(
    raw: String,
    field: &'static str,
) -> Result<T, StoreError> {
    serde_json::from_str(&raw).map_err(|_| StoreError::Corrupt(field))
}
