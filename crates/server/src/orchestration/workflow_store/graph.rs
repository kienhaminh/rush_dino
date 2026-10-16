//! Graph operations share Workflow state, command receipts, events and budget accounting.
mod commands;
mod delivery;
mod dispatch;
mod kill_switch;
mod queries;

use rushdino_common::orchestration::WorkflowGraph;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Sqlite, Transaction};

use super::{budget_accounting::parse_date, events, now_rfc3339_millis, stamp, StoreError};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GraphCommand {
    pub action: GraphAction,
    pub command_id: String,
    pub expected_version: u64,
    #[serde(default)]
    pub graph: Option<WorkflowGraph>,
    /// System pause reason; operator pauses leave it unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<PauseReason>,
    /// Lifetime USD budget for a created Workflow's priced calls (ADR 0030).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PauseReason {
    BudgetExhausted,
    KillSwitch,
    AutoPausedFailures,
}

impl PauseReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::BudgetExhausted => "budget_exhausted",
            Self::KillSwitch => rushdino_agent::safety::KILL_SWITCH,
            Self::AutoPausedFailures => rushdino_agent::safety::AUTO_PAUSED_FAILURES,
        }
    }
}

pub(crate) fn is_paused_reason(reason: &str) -> bool {
    matches!(
        reason,
        "paused" | "budget_exhausted" | "kill_switch" | "auto_paused_failures"
    )
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GraphAction {
    Create,
    Start,
    Pause,
    Resume,
    Cancel,
    Retry,
    Reconcile,
    Revise,
}

pub(crate) struct GraphAdmission<'a> {
    pub project_id: Option<&'a str>,
    pub project_agent_id: Option<&'a str>,
    pub conversation_id: &'a str,
    pub source_run_id: Option<&'a str>,
    pub provider_profile_id: &'a str,
    pub model: &'a str,
}

pub(crate) struct GraphLaunch {
    pub owner: String,
    pub workflow_id: String,
    pub revision_id: String,
    pub attempt_id: String,
    pub node: rushdino_common::orchestration::WorkflowNode,
    pub objective: String,
    pub criteria: Vec<String>,
    pub inputs: Value,
    pub provider_profile_id: String,
    pub model: String,
}

pub(crate) struct GraphCandidate {
    pub launch: GraphLaunch,
    pub work_version: i64,
    pub ordinal: i64,
}

pub(crate) const NODE_TOKEN_LIMIT: u64 = 32_768;

pub(crate) fn node_token_limit(node: &rushdino_common::orchestration::WorkflowNode) -> u64 {
    use rushdino_common::orchestration::WorkflowGraphCapability;
    match node.capability {
        WorkflowGraphCapability::Agent => NODE_TOKEN_LIMIT,
        // Sessions meter each provider call instead of reserving their run.
        WorkflowGraphCapability::AgentSession
        | WorkflowGraphCapability::Function
        | WorkflowGraphCapability::Script => 0,
    }
}

pub(crate) fn validator_passed(raw: &str, criteria: &[String], inputs: &Value) -> bool {
    dispatch::verification_passed(raw, criteria, inputs)
}

pub(super) fn budget(max_cost_usd: Option<f64>) -> rushdino_common::PilotBudget {
    rushdino_common::PilotBudget {
        id: "workflow_default".into(),
        max_attempts: 128,
        max_tokens: 0,
        max_wall_time_seconds: 86_400,
        max_planning_attempts: 1,
        max_active_processes: 4,
        max_workflow_nodes: 32,
        max_output_bytes: 65_536,
        max_artifact_bytes: 2_097_152,
        max_cost_usd,
    }
}

async fn set_state(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    state: &str,
    reason: &str,
) -> Result<(), StoreError> {
    let at = chrono::Utc::now();
    if state == "waiting_for_input" && is_paused_reason(reason) {
        sqlx::query("UPDATE works SET state=?,reason=?,paused_at=COALESCE(paused_at,?) WHERE owner_id=? AND work_id=?")
            .bind(state)
            .bind(reason)
            .bind(stamp(at))
            .bind(owner)
            .bind(work)
            .execute(&mut **tx)
            .await?;
    } else {
        let (deadline, paused): (String, Option<String>) = sqlx::query_as(
            "SELECT deadline_at,paused_at FROM works WHERE owner_id=? AND work_id=?",
        )
        .bind(owner)
        .bind(work)
        .fetch_one(&mut **tx)
        .await?;
        let deadline = match paused {
            Some(paused) => stamp(parse_date(&deadline)? + (at - parse_date(&paused)?)),
            None => deadline,
        };
        sqlx::query("UPDATE works SET state=?,reason=?,deadline_at=?,paused_at=NULL WHERE owner_id=? AND work_id=?")
            .bind(state)
            .bind(reason)
            .bind(deadline)
            .bind(owner)
            .bind(work)
            .execute(&mut **tx)
            .await?;
    }
    let revision: String =
        sqlx::query_scalar("SELECT revision_id FROM works WHERE owner_id=? AND work_id=?")
            .bind(owner)
            .bind(work)
            .fetch_one(&mut **tx)
            .await?;
    events::bump_workflow(
        tx,
        owner,
        work,
        "workflow_state",
        &serde_json::json!({"state":state,"reason":reason,"revisionId":revision}),
        &now_rfc3339_millis(),
    )
    .await?;
    Ok(())
}

fn encode(value: &impl Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::invalid("invalid_graph_command"))
}

#[cfg(test)]
mod tests;
