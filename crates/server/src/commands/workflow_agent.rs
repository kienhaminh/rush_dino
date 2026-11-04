//! `agent.run`: a Workflow script stage hands one task to RushDino's own agent, confined to a
//! workspace of its Project or an environment worktree of its Workflow (ADR 0056).
use std::{
    path::{Component, Path, PathBuf},
    time::Duration,
};

use async_trait::async_trait;
use rushdino_agent::{WorkflowAgentOutcome, WorkflowAgentStatus};
use rushdino_common::{
    commands::{CommandError, ErrorCode},
    Result,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{task, Invocation};

const DEFAULT_TIMEOUT_SECS: u64 = 1800;
const MAX_TIMEOUT_SECS: u64 = 1800;
const MAX_PROMPT_BYTES: usize = 32 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AgentRunArgs {
    prompt: String,
    workspace_id: Option<String>,
    /// An environment of the Workflow or Task; the agent works in its worktree.
    environment_id: Option<String>,
    cwd: Option<String>,
    timeout_secs: Option<u64>,
    /// A teammate definition whose system prompt the session uses.
    agent: Option<String>,
    model_tier: Option<rushdino_providers::ModelTier>,
}

/// One admitted `agent.run` call, bound to its Workflow attempt.
pub(crate) struct WorkflowAgentCall {
    pub workflow_id: String,
    pub attempt_id: String,
    pub call_id: String,
    pub agent: Option<String>,
    pub model_tier: Option<rushdino_providers::ModelTier>,
    pub prompt: String,
    pub workspace: PathBuf,
    pub project_id: String,
    pub environment: Vec<(String, String)>,
    pub chat: Option<String>,
    pub timeout: Duration,
}

/// Runs `agent.run` sessions on the runtime's agent engine with the Workflow's model.
#[async_trait]
pub(crate) trait WorkflowAgents: Send + Sync {
    async fn run(&self, call: WorkflowAgentCall) -> Result<WorkflowAgentOutcome>;
}

/// Admits and runs one `agent.run` call: only a live, non-validating Workflow script stage may
/// start one, in a workspace of its Project or a ready environment of its Workflow, while the
/// kill switch is released. Cancelling the stage abandons the session.
pub(crate) async fn run(
    call: &Invocation<'_>,
    args: AgentRunArgs,
) -> std::result::Result<Value, CommandError> {
    if args.prompt.trim().is_empty() || args.prompt.len() > MAX_PROMPT_BYTES {
        return Err(CommandError::invalid("prompt must be 1-32768 bytes"));
    }
    if args
        .agent
        .as_deref()
        .is_some_and(|agent| agent.trim().is_empty() || agent.len() > 128)
    {
        return Err(CommandError::invalid("agent must contain 1-128 bytes"));
    }
    if args.workspace_id.is_some() == args.environment_id.is_some() {
        return Err(CommandError::invalid(
            "pass exactly one of workspaceId and environmentId",
        ));
    }
    let timeout_secs = args.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if !(1..=MAX_TIMEOUT_SECS).contains(&timeout_secs) {
        return Err(CommandError::invalid("timeoutSecs must be 1-1800"));
    }
    let task = call.task.ok_or_else(|| task::task_not_found("none"))?;
    let binding = sqlx::query(
        "SELECT b.work_id,b.attempt_id,b.stage,w.conversation_id \
         FROM workflow_script_bindings b JOIN works w \
         ON w.work_id = b.work_id AND w.owner_id = b.owner_id \
         JOIN workflow_attempts a ON a.attempt_id = b.attempt_id AND a.work_id = b.work_id \
         JOIN work_project_context p ON p.work_id = w.work_id \
         WHERE b.task_id = ? AND b.project_id = ? \
           AND p.project_id = b.project_id AND w.state IN ('executing','waiting_for_input') \
           AND w.reason <> 'deleted' AND a.status = 'running' AND b.state = 'running'",
    )
    .bind(&task.task_id)
    .bind(&task.project_id)
    .fetch_optional(call.tasks.pool())
    .await
    .map_err(|_| {
        CommandError::new(
            ErrorCode::ExecutionFailed,
            "workflow agent binding lookup failed",
        )
    })?
    .ok_or_else(|| {
        CommandError::new(
            ErrorCode::CapabilityDenied,
            "agent.run requires a live workflow script binding",
        )
    })?;
    let stage: String = binding.get("stage");
    if super::workflow::is_validator_stage(&stage) {
        return Err(CommandError::new(
            ErrorCode::CapabilityDenied,
            "agent sessions are not granted to validation stages",
        ));
    }
    if call.runtime.kill_switch.engaged() {
        return Err(CommandError::new(
            ErrorCode::Halted,
            "the kill switch is engaged",
        ));
    }
    let service = call.processes.service().ok_or_else(|| {
        CommandError::new(
            ErrorCode::ExecutionFailed,
            "workflow command service is unavailable",
        )
    })?;
    let agents = service.workflow_agents.get().cloned().ok_or_else(|| {
        CommandError::new(
            ErrorCode::CommandUnavailable,
            "the agent runtime is unavailable",
        )
    })?;
    let (workspace, environment) = match (&args.workspace_id, &args.environment_id) {
        (Some(workspace), _) => {
            let (_root, cwd, _) = call
                .processes
                .resolve(task, workspace, args.cwd.as_deref())
                .await?;
            (cwd, Vec::new())
        }
        (None, Some(id)) => environment_cwd(call, id, args.cwd.as_deref()).await?,
        (None, None) => unreachable!("one of them was required above"),
    };
    let (_, mut cancellation) = service.workflow_cancellation_channel(&task.task_id);
    let run = agents.run(WorkflowAgentCall {
        workflow_id: binding.get("work_id"),
        attempt_id: binding.get("attempt_id"),
        call_id: call.invocation_id.unwrap_or(call.request_id).to_owned(),
        agent: args.agent,
        model_tier: args.model_tier,
        prompt: args.prompt,
        workspace,
        project_id: task.project_id.clone(),
        environment,
        chat: binding.get("conversation_id"),
        timeout: Duration::from_secs(timeout_secs),
    });
    let outcome = tokio::select! {
        result = run => result.map_err(|error| {
            CommandError::new(ErrorCode::ExecutionFailed, error.to_string())
        })?,
        changed = cancellation.changed() => {
            let _ = changed;
            return Err(CommandError::new(ErrorCode::ExecutionFailed, "the agent session was cancelled"));
        }
    };
    let data = json!({
        "agent": outcome.agent,
        "status": outcome.status.as_str(),
        "result": outcome.result,
        "changedFiles": outcome.changed_files,
    });
    match outcome.status {
        WorkflowAgentStatus::Succeeded => Ok(data),
        WorkflowAgentStatus::TimedOut => Err(CommandError::new(
            ErrorCode::ExecutionFailed,
            format!("the agent session timed out after {timeout_secs} seconds"),
        )
        .with_details(data)),
        WorkflowAgentStatus::Failed => Err(CommandError::new(
            ErrorCode::ExecutionFailed,
            "the agent session failed",
        )
        .with_details(data)),
    }
}

/// The working directory and `RUSHDINO_ENV_*` variables of a session in a ready environment
/// of the calling stage's Workflow or Task; `cwd` is relative to its worktree.
async fn environment_cwd(
    call: &Invocation<'_>,
    id: &str,
    cwd: Option<&str>,
) -> std::result::Result<(PathBuf, Vec<(String, String)>), CommandError> {
    let stage = super::environment::stage(call).await?;
    let environments = super::environment::environments(call)?;
    let record = super::environment::usable(call, &environments, &stage, id).await?;
    if record.state != crate::environments::EnvironmentState::Ready {
        return Err(CommandError::new(
            ErrorCode::TaskInactive,
            format!(
                "environment {id} is {}; start it before a session",
                record.state.as_str()
            ),
        ));
    }
    let root = record
        .worktree
        .canonicalize()
        .map_err(|error| CommandError::new(ErrorCode::ExecutionFailed, error.to_string()))?;
    let dir = match cwd {
        None => root.clone(),
        Some(relative) => {
            let relative = Path::new(relative);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_)))
            {
                return Err(CommandError::new(
                    ErrorCode::PathDenied,
                    "cwd must be a relative path inside the environment",
                ));
            }
            root.join(relative).canonicalize().map_err(|error| {
                CommandError::invalid(format!("cwd is not a directory: {error}"))
            })?
        }
    };
    if !dir.starts_with(&root) || !dir.is_dir() {
        return Err(CommandError::new(
            ErrorCode::PathDenied,
            "cwd must stay inside the environment",
        ));
    }
    // Only the environment's own facts reach the agent's prompt; database variables stay out
    // of what the provider sees.
    let vars = environments
        .session_vars(&record)
        .await
        .map_err(|error| CommandError::new(ErrorCode::ExecutionFailed, error.to_string()))?
        .into_iter()
        .filter(|(name, _)| name.starts_with("RUSHDINO_ENV_"))
        .collect();
    Ok((dir, vars))
}
