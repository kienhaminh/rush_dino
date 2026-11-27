//! Run command admission and observation, shared by command and transport adapters.
use std::{collections::HashSet, time::Duration};

use rushdino_agent::{
    caller::{self, Caller},
    conversation::ConversationManager,
    AgentRuntime, RunSnapshot, RunStart, RunState,
};
use rushdino_common::{commands::CommandStatus, AppError, Result};
use rushdino_providers::types::ThinkingLevel;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use crate::runtime_state::RuntimeState;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartRunInput {
    pub message: String,
    #[serde(default, deserialize_with = "non_null")]
    pub conversation_id: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    pub session_id: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    pub profile_id: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    pub model: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    pub thinking_mode: Option<ThinkingLevel>,
    #[serde(default)]
    pub skill_names: Vec<String>,
}

impl StartRunInput {
    pub fn validate(&self) -> Result<()> {
        nonempty(&self.message, "message")?;
        for (name, value) in [
            ("conversationId", &self.conversation_id),
            ("sessionId", &self.session_id),
            ("profileId", &self.profile_id),
            ("model", &self.model),
        ] {
            if let Some(value) = value {
                nonempty(value, name)?;
            }
        }
        if self.skill_names.len() > 8 {
            return Err(AppError::Validation(
                "At most 8 skills can be selected for a run".into(),
            ));
        }
        let mut seen = HashSet::new();
        for name in &self.skill_names {
            rushdino_common::skill_format::validate_name(name)?;
            if !seen.insert(name) {
                return Err(AppError::Validation(
                    "skillNames must not contain duplicates".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GetRunInput {
    pub id: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitUntil {
    #[default]
    Actionable,
    Terminal,
}

impl WaitUntil {
    pub fn require_terminal(self) -> bool {
        matches!(self, Self::Terminal)
    }

    fn matches(self, state: RunState) -> bool {
        if self.require_terminal() {
            state.is_terminal()
        } else {
            state.is_wait_target()
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitRunInput {
    pub id: String,
    #[serde(default)]
    pub until: WaitUntil,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

impl WaitRunInput {
    pub fn validate(&self) -> Result<()> {
        nonempty(&self.id, "id")?;
        if self.timeout_ms > 60_000 {
            return Err(AppError::Validation(
                "timeoutMs must be between 0 and 60000".into(),
            ));
        }
        Ok(())
    }
}

/// The bypass is only for a host-owned observer that holds no shell/temp execution fence.
#[derive(Clone, Copy)]
pub enum WaitExecution {
    Shell,
    ShellFree,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunData {
    pub run: RunProjection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunProjection {
    pub id: String,
    pub state: RunState,
    pub outcome: RunOutcome,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Success,
    Failure,
    Aborted,
    Pending,
}

/// Control metadata belongs in the command envelope, not in `data`.
pub struct RunOperationResult {
    pub status: CommandStatus,
    pub replayed: bool,
    pub data: Option<RunData>,
}

impl RunOperationResult {
    fn unknown() -> Self {
        Self {
            status: CommandStatus::Unknown,
            replayed: false,
            data: None,
        }
    }
}

/// `logical_owner` is a trusted authenticated identity, stable across
/// credential rotation; adapters must never accept it from command arguments.
pub async fn start(
    state: &RuntimeState,
    logical_owner: &str,
    caller: Option<&Caller>,
    request_id: &str,
    input: StartRunInput,
) -> Result<RunOperationResult> {
    start_with_mission(state, logical_owner, caller, request_id, input, None).await
}

pub async fn start_with_mission(
    state: &RuntimeState,
    logical_owner: &str,
    caller: Option<&Caller>,
    request_id: &str,
    input: StartRunInput,
    mission_id: Option<String>,
) -> Result<RunOperationResult> {
    input.validate()?;
    nonempty(logical_owner, "authenticated owner")?;
    nonempty(request_id, "requestId")?;
    let conversation_id = input.conversation_id.as_deref().unwrap_or("desktop");
    // Authorization runs before revealing either a receipt or a payload conflict. Admission
    // preconditions (including today's provider and skill state) run only for new work.
    let conversations = ConversationManager::new(state.pool());
    conversations
        .get_owned_conversation("local", conversation_id)
        .await?;
    caller::may_start_turn(caller)?;
    caller::ensure_sees_session(caller, "conversation")?;
    let digest = rushdino_common::digest::sha256_hex(
        json!({
            "commandId":"run.start", "contractVersion":1, "input":input,
            "conversationId":conversation_id, "relaySessionId":null,
        })
        .to_string(),
    );
    let runtime = state.agent_runtime();
    let prior = match runtime
        .lookup_run_command(logical_owner, request_id, &digest)
        .await
    {
        Ok(prior) => prior,
        Err(error) => return observation_error(error),
    };
    if let Some(admission) = prior {
        return replay(&runtime, caller, admission.receipt()).await;
    }
    let engine = state.engine()?;
    let selected_skills = engine.select_run_skills(input.skill_names.clone())?;
    let mut overrides = crate::run_overrides::resolve_runtime_run_overrides(
        state,
        input.profile_id.clone(),
        input.model.clone(),
        input.thinking_mode.clone(),
    )
    .await?;
    overrides.selected_skills = selected_skills;
    overrides.mission_id = mission_id.filter(|s| !s.trim().is_empty());
    let admission = match runtime
        .reserve_run_command(logical_owner, request_id, &digest)
        .await
    {
        Ok(admission) => admission,
        Err(error) => return observation_error(error),
    };
    if !admission.is_reserved() {
        return replay(&runtime, caller, admission.receipt()).await;
    }
    let session_id = input
        .session_id
        .clone()
        .unwrap_or_else(|| format!("ui-run-{}", uuid::Uuid::new_v4()));
    let snapshot = match engine
        .start_run(
            caller,
            RunStart {
                session_id: &session_id,
                conversation_id,
                message: &input.message,
                overrides,
            },
        )
        .await
    {
        Ok(snapshot) => snapshot,
        Err(error) => {
            tracing::warn!(%error, "reserved run admission did not return a trustworthy snapshot");
            return Ok(RunOperationResult::unknown());
        }
    };
    // Admission inserts a queued run; execution may already have advanced its snapshot.
    let data = RunData {
        run: RunProjection {
            id: snapshot.id.clone(),
            state: RunState::Queued,
            outcome: RunOutcome::Pending,
            error: None,
        },
    };
    let receipt = serde_json::to_value(&data)
        .map_err(|_| AppError::Agent("invalid run admission projection".into()))?;
    if let Err(error) = runtime
        .complete_run_command(logical_owner, request_id, &digest, &snapshot.id, &receipt)
        .await
    {
        tracing::warn!(%error, run_id=%snapshot.id, "run admission receipt could not be confirmed");
        return Ok(RunOperationResult::unknown());
    }
    Ok(RunOperationResult {
        status: CommandStatus::Accepted,
        replayed: false,
        data: Some(data),
    })
}

async fn replay(
    runtime: &AgentRuntime,
    caller: Option<&Caller>,
    receipt: Option<&Value>,
) -> Result<RunOperationResult> {
    let Some(data) =
        receipt.and_then(|receipt| serde_json::from_value::<RunData>(receipt.clone()).ok())
    else {
        return Ok(RunOperationResult::unknown());
    };
    if let Err(error) = runtime.ensure_sees_run(&data.run.id, caller).await {
        return observation_error(error);
    }
    Ok(RunOperationResult {
        status: CommandStatus::Accepted,
        replayed: true,
        data: Some(data),
    })
}

pub async fn get(
    state: &RuntimeState,
    caller: Option<&Caller>,
    input: GetRunInput,
) -> Result<RunOperationResult> {
    nonempty(&input.id, "id")?;
    let runtime = state.agent_runtime();
    if let Err(error) = runtime.ensure_sees_run(&input.id, caller).await {
        return observation_error(error);
    }
    let snapshot = match runtime.get_run(&input.id).await {
        Ok(snapshot) => snapshot,
        Err(error) => return observation_error(error),
    };
    Ok(RunOperationResult {
        status: CommandStatus::Succeeded,
        replayed: false,
        data: Some(project_snapshot(&snapshot)),
    })
}

pub async fn wait(
    state: &RuntimeState,
    caller: Option<&Caller>,
    input: WaitRunInput,
    execution: WaitExecution,
) -> Result<RunOperationResult> {
    input.validate()?;
    let runtime = state.agent_runtime();
    if let Err(error) = runtime.ensure_sees_run(&input.id, caller).await {
        return observation_error(error);
    }
    if matches!(execution, WaitExecution::Shell)
        && input.timeout_ms != 0
        && caller.is_some_and(|caller| {
            !caller.workspace_only
                || caller.workspace.as_ref().is_none_or(|workspace| {
                    rushdino_agent::seatbelt::writes_temp(&[std::path::PathBuf::from(workspace)])
                })
        })
    {
        match runtime.get_run(&input.id).await {
            Ok(snapshot) if !snapshot.state.is_terminal() => return Err(AppError::Validation(
                "a temp-capable shell cannot block on another run; use one literal `rushdino run wait --id <id>` tool call, not a shell wrapper or polling loop".into(),
            )),
            Err(error) => return observation_error(error),
            _ => {}
        }
    }
    let snapshot = match runtime
        .wait_for_run(
            &input.id,
            Duration::from_millis(input.timeout_ms),
            input.until.require_terminal(),
        )
        .await
    {
        Ok(snapshot) => snapshot,
        Err(error) => return observation_error(error),
    };
    Ok(RunOperationResult {
        status: if input.until.matches(snapshot.state) {
            CommandStatus::Succeeded
        } else {
            CommandStatus::Accepted
        },
        replayed: false,
        data: Some(project_snapshot(&snapshot)),
    })
}

fn observation_error(error: AppError) -> Result<RunOperationResult> {
    match error {
        AppError::Db(error) if matches!(error.as_ref(), sqlx::Error::RowNotFound) => {
            Err(AppError::NotFound("run not found".into()))
        }
        AppError::Db(_) | AppError::Io(_) => Ok(RunOperationResult::unknown()),
        other => Err(other),
    }
}

fn project_snapshot(snapshot: &RunSnapshot) -> RunData {
    let outcome = match snapshot.state {
        RunState::Completed => RunOutcome::Success,
        RunState::Failed => RunOutcome::Failure,
        RunState::Aborted => RunOutcome::Aborted,
        _ => RunOutcome::Pending,
    };
    RunData {
        run: RunProjection {
            id: snapshot.id.clone(),
            state: snapshot.state,
            outcome,
            // Provider/tool errors can contain credentials. This observation never exposes them.
            error: snapshot
                .error
                .as_ref()
                .map(|_| "Run execution reported an error.".to_owned()),
        },
    }
}

fn default_timeout() -> u64 {
    25_000
}

fn nonempty(value: &str, name: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(AppError::Validation(format!("{name} must not be blank")))
    } else {
        Ok(())
    }
}

fn non_null<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[cfg(test)]
#[path = "run_operations_tests.rs"]
mod tests;
