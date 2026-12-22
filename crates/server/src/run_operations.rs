//! Run command admission and observation, shared by command and transport adapters.
use std::{collections::HashSet, time::Duration};

use rushdino_agent::{
    caller::{self, Caller},
    conversation::ConversationManager,
    AgentRuntime, RunListFilter, RunSnapshot, RunStart, RunState,
};
use rushdino_common::{error::RefusalKind, AppError, Result};
use rushdino_providers::types::ThinkingLevel;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use crate::{runtime_state::RuntimeState, state::AppState};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOperationStatus {
    Accepted,
    Succeeded,
    Unknown,
}

/// Control metadata belongs in the operation result, not in `data`.
pub struct RunOperationResult {
    pub status: RunOperationStatus,
    #[cfg(test)]
    pub replayed: bool,
    pub data: Option<RunData>,
    pub snapshot: Option<RunSnapshot>,
}

impl RunOperationResult {
    fn unknown() -> Self {
        Self {
            status: RunOperationStatus::Unknown,
            #[cfg(test)]
            replayed: false,
            data: None,
            snapshot: None,
        }
    }
}

/// `logical_owner` is a trusted authenticated identity, stable across
/// credential rotation; adapters must never accept it from command arguments.
#[cfg(test)]
pub async fn start(
    state: &RuntimeState,
    logical_owner: &str,
    caller: Option<&Caller>,
    request_id: &str,
    input: StartRunInput,
) -> Result<RunOperationResult> {
    start_with_mission_source(state, logical_owner, caller, request_id, input, None, None).await
}

async fn start_with_mission_source(
    state: &RuntimeState,
    logical_owner: &str,
    caller: Option<&Caller>,
    request_id: &str,
    input: StartRunInput,
    mission_id: Option<String>,
    operator_source: Option<String>,
) -> Result<RunOperationResult> {
    input.validate()?;
    crate::input_guard::validate_inbound_text(&input.message)?;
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
            "conversationId":conversation_id,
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
    let mut mission_id = mission_id.filter(|s| !s.trim().is_empty());
    let mut operator_source = operator_source;
    let space_mission: Option<String> =
        sqlx::query_scalar("SELECT mission_id FROM space_files WHERE conversation_id = ?1 LIMIT 1")
            .bind(conversation_id)
            .fetch_optional(state.pool().as_ref())
            .await?;
    if let Some(bound_mission) = space_mission.filter(|s| !s.trim().is_empty()) {
        if mission_id.as_deref().is_some_and(|m| m != bound_mission) {
            return Err(AppError::Validation(
                "conversation belongs to a different Space mission".into(),
            ));
        }
        let pinned: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM mission_folders WHERE mission_id = ?1)",
        )
        .bind(&bound_mission)
        .fetch_one(state.pool().as_ref())
        .await?;
        if pinned {
            return Err(AppError::forbidden(
                "legacy_space_mission",
                "This chat is pinned to a previous server folder",
            ));
        }
        mission_id = Some(bound_mission);
        if caller.is_none() && operator_source.is_none() {
            operator_source = Some(input.message.clone());
        }
    }
    overrides.mission_id = mission_id;
    overrides.operator_source = operator_source;
    let session_id = input
        .session_id
        .clone()
        .unwrap_or_else(|| format!("ui-run-{}", uuid::Uuid::new_v4()));
    let admission = match engine
        .start_run_with_receipt(
            caller,
            RunStart {
                session_id: &session_id,
                conversation_id,
                message: &input.message,
                overrides,
            },
            logical_owner,
            request_id,
            &digest,
        )
        .await
    {
        Ok(admission) => admission,
        Err(error) => return observation_error(error),
    };
    let receipt = match admission {
        rushdino_agent::AtomicRunAdmission::Replayed(receipt) => {
            return replay(&runtime, caller, receipt.as_ref()).await;
        }
        rushdino_agent::AtomicRunAdmission::Accepted(receipt) => receipt,
    };
    let data: RunData = serde_json::from_value(receipt)
        .map_err(|_| AppError::Agent("invalid run admission projection".into()))?;
    Ok(RunOperationResult {
        status: RunOperationStatus::Accepted,
        #[cfg(test)]
        replayed: false,
        data: Some(data),
        snapshot: None,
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
        status: RunOperationStatus::Accepted,
        #[cfg(test)]
        replayed: true,
        data: Some(data),
        snapshot: None,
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
        status: RunOperationStatus::Succeeded,
        #[cfg(test)]
        replayed: false,
        data: Some(project_snapshot(&snapshot)),
        snapshot: Some(snapshot),
    })
}

pub async fn wait(
    state: &RuntimeState,
    caller: Option<&Caller>,
    input: WaitRunInput,
) -> Result<RunOperationResult> {
    input.validate()?;
    let runtime = state.agent_runtime();
    if let Err(error) = runtime.ensure_sees_run(&input.id, caller).await {
        return observation_error(error);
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
            RunOperationStatus::Succeeded
        } else {
            RunOperationStatus::Accepted
        },
        #[cfg(test)]
        replayed: false,
        data: Some(project_snapshot(&snapshot)),
        snapshot: Some(snapshot),
    })
}

fn observation_error(error: AppError) -> Result<RunOperationResult> {
    match error {
        AppError::NotFound(_) => Err(AppError::NotFound("run not found".into())),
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteeringInput {
    pub run_id: String,
    pub request_id: Option<String>,
}

impl SteeringInput {
    pub(crate) fn request_id_or_new(&self) -> String {
        self.request_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
    }
}

pub(crate) fn logical_owner(owner_id: &str) -> String {
    rushdino_common::digest::sha256_hex(json!([owner_id, Option::<Value>::None]).to_string())
}

/// Admits an operator-owned HTTP run (optionally pinned to a Space mission) with an optional
/// durable idempotency `request_id` and returns its current `RunSnapshot`.
pub(crate) async fn start_run(
    state: &AppState,
    request_id: Option<String>,
    input: StartRunInput,
    mission_id: Option<String>,
) -> Result<RunSnapshot> {
    start_http_run_in_with_request_id(
        state.runtime.as_ref(),
        &state.operator.principal().id,
        request_id,
        input,
        mission_id,
    )
    .await
}

pub(crate) async fn start_http_run_in_with_request_id(
    runtime: &RuntimeState,
    operator_id: &str,
    request_id: Option<String>,
    input: StartRunInput,
    mission_id: Option<String>,
) -> Result<RunSnapshot> {
    start_http_run_in_with_source(runtime, operator_id, request_id, input, mission_id, None).await
}

pub(crate) async fn start_http_run_in_with_source(
    runtime: &RuntimeState,
    operator_id: &str,
    request_id: Option<String>,
    input: StartRunInput,
    mission_id: Option<String>,
    operator_source: Option<String>,
) -> Result<RunSnapshot> {
    let logical_owner = logical_owner(operator_id);
    let request_id = match request_id {
        Some(raw) => {
            nonempty(&raw, "requestId")?;
            raw
        }
        None => uuid::Uuid::new_v4().to_string(),
    };
    let admission = start_with_mission_source(
        runtime,
        &logical_owner,
        None,
        &request_id,
        input,
        mission_id,
        operator_source,
    )
    .await?;
    let data = match (admission.status, admission.data) {
        (RunOperationStatus::Accepted | RunOperationStatus::Succeeded, Some(data)) => data,
        _ => {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "run_admission_unknown",
                message: format!(
                    "Run admission outcome is unknown for request {request_id}. Inspect existing runs before submitting new work; this request was not retried."
                ),
            });
        }
    };
    runtime
        .agent_runtime()
        .get_run(&data.run.id)
        .await
        .map_err(|error| {
            tracing::warn!(%error, run_id = %data.run.id, "admitted HTTP run snapshot is unavailable");
            AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "run_snapshot_unavailable",
                message: format!(
                    "Run {} was admitted, but its current snapshot could not be read. Inspect this run; do not resubmit the work.",
                    data.run.id
                ),
            }
        })
}

pub(crate) async fn abort_http_run(runtime: &RuntimeState, run_id: &str) -> Result<RunSnapshot> {
    let engine = runtime.engine()?;
    engine.ensure_sees_run(run_id, None).await?;
    let snapshot = engine.abort_run(run_id).await?;
    if let Some(conversation_id) = snapshot.conversation_id.as_deref() {
        runtime
            .live_stream_bus()
            .reset(conversation_id, &snapshot.id);
    }
    let _ = runtime.system_broker().discard_run_decisions(run_id).await;
    Ok(engine.get_run(run_id).await.unwrap_or(snapshot))
}

fn non_null<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

pub(crate) async fn steer_http_run(
    state: &AppState,
    run_id: &str,
    request_id: &str,
    message: &str,
) -> Result<RunSnapshot> {
    let engine = state.engine()?;
    let run = state.runtime.agent_runtime().get_run(run_id).await?;
    if let Some(conv_id) = run.conversation_id.as_deref() {
        let space_mission: Option<String> = sqlx::query_scalar(
            "SELECT mission_id FROM space_files WHERE conversation_id = ?1 LIMIT 1",
        )
        .bind(conv_id)
        .fetch_optional(state.pool().as_ref())
        .await?;
        if let Some(bound_mission) = space_mission.filter(|s| !s.trim().is_empty()) {
            let pinned: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM mission_folders WHERE mission_id = ?1)",
            )
            .bind(&bound_mission)
            .fetch_one(state.pool().as_ref())
            .await?;
            if pinned {
                return Err(AppError::forbidden(
                    "legacy_space_mission",
                    "This chat is pinned to a previous server folder",
                ));
            }
            return engine
                .steer_run_with_operator_source(run_id, request_id, message, message)
                .await;
        }
    }
    engine.steer_run(run_id, request_id, message).await
}

pub(crate) async fn list_runs(state: &AppState, filter: RunListFilter) -> Result<Vec<RunSnapshot>> {
    match state.engine_opt() {
        Some(engine) => engine.list_runs(filter, None).await,
        None => state.runtime.agent_runtime().list_runs(filter).await,
    }
}

pub(crate) async fn list_background_runs(state: &AppState) -> Result<Vec<RunSnapshot>> {
    match state.engine_opt() {
        Some(engine) => engine.list_background_actions(100).await,
        None => {
            rushdino_agent::list_background_actions_in(
                state.pool().as_ref(),
                state.runtime.agent_runtime().as_ref(),
                100,
            )
            .await
        }
    }
}

#[cfg(test)]
#[path = "run_operations_tests.rs"]
mod tests;
