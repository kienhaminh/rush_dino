use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use uuid::Uuid;

use rushdino_agent::{InputRequestResult, RunKind, RunListFilter, RunSnapshot, RunState};
use rushdino_common::{commands::CommandStatus, error::RefusalKind, AppError, Result};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRunRequest {
    pub message: String,
    #[serde(default, rename = "permissionPolicy", alias = "permission_policy")]
    pub _permission_policy: rushdino_agent::caller::PermissionPolicy,
    #[serde(default)]
    pub skill_names: Vec<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    #[serde(alias = "profile_id")]
    pub profile_id: Option<String>,
    pub model: Option<String>,
    #[serde(alias = "thinking_mode")]
    pub thinking_mode: Option<rushdino_providers::types::ThinkingLevel>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunsQuery {
    pub kind: Option<RunKind>,
    pub state: Option<RunState>,
    pub source: Option<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WaitQuery {
    pub timeout_ms: Option<u64>,
    pub require_terminal: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SteerRunRequest {
    pub message: String,
    pub request_id: String,
}

pub async fn steer_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<SteerRunRequest>,
) -> Result<Json<RunSnapshot>> {
    Ok(Json(
        state
            .engine()?
            .steer_run(&run_id, &payload.request_id, &payload.message)
            .await?,
    ))
}

pub async fn create_run(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(payload): Json<CreateRunRequest>,
) -> Result<Json<RunSnapshot>> {
    let started = std::time::Instant::now();
    let caller = agent.caller();
    // Legacy HTTP normalized selections before admission; command arguments remain strict.
    let mut seen_skills = std::collections::HashSet::new();
    let skill_names = payload
        .skill_names
        .into_iter()
        .filter(|name| seen_skills.insert(name.clone()))
        .collect();
    let owner = state.operator.principal().id;
    let identity = caller.as_ref().map(|caller| {
        serde_json::json!({
            "actor":caller.actor, "turn":caller.turn, "session":caller.session,
            "run":caller.run, "rootSession":caller.root_session, "rootRun":caller.root_run,
            "conversation":caller.conversation, "rootConversation":caller.root_conversation,
        })
    });
    let logical_owner =
        rushdino_common::digest::sha256_hex(serde_json::json!([owner, identity]).to_string());
    // Legacy HTTP has no retry key: each request is a new admission, not a retry promise.
    let request_id = Uuid::new_v4().to_string();
    let admission = crate::run_operations::start(
        state.runtime.as_ref(),
        &logical_owner,
        caller.as_ref(),
        &request_id,
        crate::run_operations::StartRunInput {
            message: payload.message,
            conversation_id: payload.conversation_id,
            session_id: payload.session_id,
            profile_id: payload.profile_id,
            model: payload.model,
            thinking_mode: payload.thinking_mode,
            skill_names,
        },
    )
    .await?;
    let data = match (admission.status, admission.data) {
        (CommandStatus::Accepted | CommandStatus::Succeeded, Some(data)) => data,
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
    tracing::info!(target: "rushdino_latency", run_id = %data.run.id,
        elapsed_us = started.elapsed().as_micros() as u64, "http_run_admission_latency");
    let run = state
        .runtime
        .agent_runtime()
        .get_run(&data.run.id)
        .await
        .map_err(|error| {
            tracing::warn!(%error, run_id=%data.run.id, "admitted HTTP run snapshot is unavailable");
            AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "run_snapshot_unavailable",
                message: format!(
                    "Run {} was admitted, but its current snapshot could not be read. Inspect this run; do not resubmit the work.",
                    data.run.id
                ),
            }
        })?;
    Ok(Json(run))
}

pub async fn list_runs(
    Query(query): Query<RunsQuery>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let caller = agent.caller();
    let filter = RunListFilter {
        kind: query.kind,
        state: query.state,
        source: query.source,
        session_id: query.session_id,
        conversation_id: query.conversation_id,
        reach: Some(rushdino_agent::caller::SessionReach::of(caller.as_ref())),
        limit: query.limit.unwrap_or(50),
    };
    let items = match state.engine_opt() {
        Some(engine) => engine.list_runs(filter, caller.as_ref()).await?,
        None => state.runtime.agent_runtime().list_runs(filter).await?,
    };
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn get_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<rushdino_agent::RunDetail>> {
    let engine = state.engine()?;
    let detail = engine
        .get_run_detail(&run_id, 100, agent.caller().as_ref())
        .await?;
    Ok(Json(detail))
}

/// Titles a completed run in a few words, once, and returns the title.
pub async fn summarize_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let summary = state.engine()?.summarize_run(&run_id).await?;
    Ok(Json(serde_json::json!({ "summary": summary })))
}

pub async fn abort_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<RunSnapshot>> {
    let engine = state.engine()?;
    engine
        .ensure_sees_run(&run_id, agent.caller().as_ref())
        .await?;
    let snapshot = engine.abort_run(&run_id).await?;

    if let Some(request) = state.input_gate.find_pending_for_run(&run_id).await {
        let _ = state
            .input_gate
            .resolve(&request.request_id, InputRequestResult::cancelled())
            .await;
    }

    let refreshed = engine.get_run(&run_id).await.unwrap_or(snapshot);
    Ok(Json(refreshed))
}

pub async fn wait_for_run(
    Path(run_id): Path<String>,
    Query(query): Query<WaitQuery>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<RunSnapshot>> {
    let engine = state.engine()?;
    let snapshot = engine
        .wait_for_run(
            &run_id,
            Duration::from_millis(query.timeout_ms.unwrap_or(25_000)),
            query.require_terminal.unwrap_or(false),
            agent.caller().as_ref(),
        )
        .await?;
    Ok(Json(snapshot))
}

pub async fn list_session_runs(
    Path(session_id): Path<String>,
    Query(query): Query<RunsQuery>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items = engine
        .session_runs(
            &session_id,
            agent.caller().as_ref(),
            query.limit.unwrap_or(20),
        )
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}
