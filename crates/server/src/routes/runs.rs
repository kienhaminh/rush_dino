use std::collections::HashSet;
use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use uuid::Uuid;

use rushdino_agent::{InputRequestResult, RunKind, RunListFilter, RunSnapshot, RunState};
use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRunRequest {
    pub message: String,
    #[serde(default)]
    pub skill_names: Vec<String>,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub project_id: Option<String>,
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

pub async fn create_run(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(payload): Json<CreateRunRequest>,
) -> Result<Json<RunSnapshot>> {
    let engine = state.engine()?;
    let selected_skills = resolve_selected_skills(&engine, payload.skill_names)?;
    let session_id = payload
        .session_id
        .unwrap_or_else(|| format!("ui-run-{}", Uuid::new_v4()));
    let conversation_id = payload.conversation_id.as_deref().unwrap_or("desktop");
    let mut overrides = if payload.project_id.is_some() {
        crate::ws::resolve_project_run_overrides(
            &state,
            payload.profile_id,
            payload.model,
            payload.thinking_mode,
        )
        .await?
    } else {
        crate::ws::resolve_run_overrides(
            &state,
            payload.profile_id,
            payload.model,
            payload.thinking_mode,
        )
        .await?
    };
    overrides.selected_skills = selected_skills;
    if let Some(project) = &payload.project_id {
        // Main handing work to a Project from its own shell relays it: the task is Main's
        // words, not the operator's, and the Project run inherits Main's run.
        let relayed_by = headers
            .get(rushdino_agent::caller::CALLER_HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(rushdino_agent::caller::Caller::decode)
            .filter(|caller| caller.actor == "main")
            .map(|caller| caller.root_run.or(caller.run));
        return Ok(Json(
            engine
                .project_requests
                .enqueue_with_overrides(
                    project,
                    conversation_id,
                    &session_id,
                    &payload.message,
                    relayed_by.clone().flatten().as_deref(),
                    relayed_by.is_none(),
                    overrides,
                )
                .await?,
        ));
    }
    engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, conversation_id)
        .await?
        .admit_project(payload.project_id.as_deref())?;
    let (run, _result_rx) = engine
        .submit_http_run_with_overrides(&session_id, conversation_id, &payload.message, overrides)
        .await?;
    Ok(Json(run))
}

fn resolve_selected_skills(
    engine: &rushdino_agent::AgentEngine,
    names: Vec<String>,
) -> Result<Vec<rushdino_agent::skill_manager::LoadedSkill>> {
    let mut seen = HashSet::new();
    let names: Vec<_> = names
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect();
    if names.len() > 8 {
        return Err(AppError::Validation(
            "At most 8 skills can be selected for a run".into(),
        ));
    }
    let mut selected = Vec::with_capacity(names.len());
    for name in names {
        let skill = engine
            .skill_manager()
            .snapshot(&name)
            .map_err(|error| match error {
                AppError::Io(io_error) if io_error.kind() == std::io::ErrorKind::NotFound => {
                    AppError::Validation(format!("Selected skill '{name}' was not found"))
                }
                AppError::Validation(message) if message.contains("is disabled") => {
                    AppError::Validation(format!("Selected skill '{name}' is disabled"))
                }
                AppError::Validation(message) if message.contains("not installed") => {
                    AppError::Validation(format!("Selected skill '{name}' was not found"))
                }
                AppError::Validation(message) => {
                    AppError::Validation(format!("Selected skill '{name}' is invalid: {message}"))
                }
                other => other,
            })?;
        selected.push(skill);
    }
    Ok(selected)
}

pub async fn list_runs(
    Query(query): Query<RunsQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items = engine
        .list_runs(RunListFilter {
            kind: query.kind,
            state: query.state,
            source: query.source,
            session_id: query.session_id,
            conversation_id: query.conversation_id,
            limit: query.limit.unwrap_or(50),
        })
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn get_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<rushdino_agent::RunDetail>> {
    let engine = state.engine()?;
    let detail = engine.get_run_detail(&run_id, 100).await?;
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
) -> Result<Json<RunSnapshot>> {
    let engine = state.engine()?;
    let snapshot = engine.abort_run(&run_id).await?;
    state.commands.abort_run(&run_id).await?;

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
) -> Result<Json<RunSnapshot>> {
    let engine = state.engine()?;
    let snapshot = engine
        .wait_for_run(
            &run_id,
            Duration::from_millis(query.timeout_ms.unwrap_or(25_000)),
            query.require_terminal.unwrap_or(false),
        )
        .await?;
    Ok(Json(snapshot))
}

pub async fn list_session_runs(
    Path(session_id): Path<String>,
    Query(query): Query<RunsQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items = engine
        .list_session_runs(&session_id, query.limit.unwrap_or(20))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}
