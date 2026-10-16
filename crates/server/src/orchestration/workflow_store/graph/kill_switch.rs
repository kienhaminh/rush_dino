use super::super::{budget_settlement, ReservationSettlement, WorkflowStore};
use super::dispatch::{system_pause, uses_model_tokens, KILLED};
use super::*;
use rushdino_agent::spend::{Settlement, SpendLedger};
use serde_json::json;

impl WorkflowStore {
    /// Pauses every executing Workflow with reason `kill_switch`; returns their IDs.
    pub(crate) async fn graph_pause_for_kill_switch(&self) -> Result<Vec<String>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let workflows: Vec<(String, String)> = sqlx::query_as(
            "SELECT owner_id,work_id FROM works WHERE state='executing' ORDER BY work_id",
        )
        .fetch_all(&mut *tx)
        .await?;
        for (owner, workflow) in &workflows {
            system_pause(&mut tx, owner, workflow, PauseReason::KillSwitch).await?;
        }
        tx.commit().await?;
        Ok(workflows
            .into_iter()
            .map(|(_, workflow)| workflow)
            .collect())
    }

    /// Resumes only Workflows paused with reason `kill_switch`; the switch must already be released.
    pub(crate) async fn graph_resume_after_kill_switch(&self) -> Result<Vec<String>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let workflows: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT owner_id,work_id,work_version FROM works WHERE state='waiting_for_input' AND reason=? ORDER BY work_id",
        )
        .bind(PauseReason::KillSwitch.as_str())
        .fetch_all(&mut *tx)
        .await?;
        for (owner, workflow, version) in &workflows {
            let command = GraphCommand {
                budget_usd: None,
                action: GraphAction::Resume,
                command_id: format!("system:kill_switch_release:{workflow}:{version}"),
                expected_version: *version as u64,
                graph: None,
                reason: None,
            };
            commands::command_tx(&mut tx, owner, workflow, &command, None).await?;
        }
        tx.commit().await?;
        Ok(workflows
            .into_iter()
            .map(|(_, workflow, _)| workflow)
            .collect())
    }

    /// Closes an attempt the kill switch aborted; spend stays held and the Workflow state is unchanged.
    pub(crate) async fn graph_killed(&self, launch: &GraphLaunch) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        close_killed_tx(
            &mut tx,
            self.spend.as_deref(),
            &launch.owner,
            &launch.workflow_id,
            &launch.attempt_id,
            &launch.node.id,
            uses_model_tokens(&launch.node),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

pub(super) async fn close_killed_tx(
    tx: &mut Transaction<'_, Sqlite>,
    spend: Option<&SpendLedger>,
    owner: &str,
    workflow: &str,
    attempt: &str,
    node: &str,
    settle_spend: bool,
) -> Result<(), StoreError> {
    let at = now_rfc3339_millis();
    let changed = sqlx::query("UPDATE workflow_attempts SET status='failed',error=?,completed_at=? WHERE attempt_id=? AND owner_id=? AND status='running'")
        .bind(KILLED)
        .bind(&at)
        .bind(attempt)
        .bind(owner)
        .execute(&mut **tx)
        .await?;
    if changed.rows_affected() == 0 {
        return Ok(());
    }
    budget_settlement::settle_tx(tx, owner, workflow, attempt, ReservationSettlement::Unknown)
        .await?;
    if settle_spend {
        if let Some(spend) = spend {
            spend.settle_tx(tx, attempt, Settlement::Unknown).await?;
        }
    }
    events::bump_workflow(
        tx,
        owner,
        workflow,
        "workflow_node_finished",
        &json!({"nodeId":node,"attemptId":attempt,"status":"failed","error":KILLED}),
        &at,
    )
    .await?;
    Ok(())
}
