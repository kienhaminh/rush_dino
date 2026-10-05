use super::super::{budget_settlement, PlanStore, ReservationSettlement};
use super::dispatch::{system_pause, KILLED};
use super::*;
use rushdino_agent::spend::{Settlement, SpendLedger};
use serde_json::json;

impl PlanStore {
    /// Pauses every executing Plan with reason `kill_switch`; returns their IDs.
    pub(crate) async fn graph_pause_for_kill_switch(&self) -> Result<Vec<String>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let plans: Vec<(String, String)> = sqlx::query_as(
            "SELECT owner_id,work_id FROM works WHERE state='executing' ORDER BY work_id",
        )
        .fetch_all(&mut *tx)
        .await?;
        for (owner, plan) in &plans {
            system_pause(&mut tx, owner, plan, PauseReason::KillSwitch).await?;
        }
        tx.commit().await?;
        Ok(plans.into_iter().map(|(_, plan)| plan).collect())
    }

    /// Resumes only Plans paused with reason `kill_switch`; the switch must already be released.
    pub(crate) async fn graph_resume_after_kill_switch(&self) -> Result<Vec<String>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let plans: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT owner_id,work_id,work_version FROM works WHERE state='waiting_for_input' AND reason=? ORDER BY work_id",
        )
        .bind(PauseReason::KillSwitch.as_str())
        .fetch_all(&mut *tx)
        .await?;
        for (owner, plan, version) in &plans {
            let command = GraphCommand {
                action: GraphAction::Resume,
                command_id: format!("system:kill_switch_release:{plan}:{version}"),
                expected_version: *version as u64,
                graph: None,
                reason: None,
            };
            commands::command_tx(&mut tx, owner, plan, &command, None).await?;
        }
        tx.commit().await?;
        Ok(plans.into_iter().map(|(_, plan, _)| plan).collect())
    }

    /// Closes an attempt the kill switch aborted; spend stays held and the Plan state is unchanged.
    pub(crate) async fn graph_killed(&self, launch: &GraphLaunch) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        close_killed_tx(
            &mut tx,
            self.spend.as_deref(),
            &launch.owner,
            &launch.plan_id,
            &launch.attempt_id,
            &launch.node.id,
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
    plan: &str,
    attempt: &str,
    node: &str,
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
    budget_settlement::settle_tx(tx, owner, plan, attempt, ReservationSettlement::Unknown).await?;
    if let Some(spend) = spend {
        spend.settle_tx(tx, attempt, Settlement::Unknown).await?;
    }
    events::bump_plan(
        tx,
        owner,
        plan,
        "workflow_node_finished",
        &json!({"nodeId":node,"attemptId":attempt,"status":"failed","error":KILLED}),
        &at,
    )
    .await?;
    Ok(())
}
