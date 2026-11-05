use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use uuid::Uuid;

use rushdino_agent::{InputRequestResult, RunKind, RunListFilter, RunSnapshot, RunStart, RunState};
use rushdino_common::Result;

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRunRequest {
    pub message: String,
    #[serde(default, alias = "permission_policy")]
    pub permission_policy: rushdino_agent::caller::PermissionPolicy,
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
    agent: crate::routes::RequestCaller,
    Json(payload): Json<CreateRunRequest>,
) -> Result<Json<RunSnapshot>> {
    let engine = state.engine()?;
    let selected_skills = engine.select_run_skills(payload.skill_names)?;
    let caller = agent.caller();
    let relay_session = caller
        .as_ref()
        .filter(|caller| payload.project_id.is_some() && caller.is_main())
        .and_then(|caller| caller.root_session.as_deref().or(caller.session.as_deref()));
    if relay_session.is_some()
        && payload
            .session_id
            .as_deref()
            .is_some_and(|session| Some(session) != relay_session)
    {
        return Err(rushdino_common::AppError::Validation(
            "A Project relay must keep its originating session.".into(),
        ));
    }
    let session_id = relay_session
        .map(str::to_owned)
        .or(payload.session_id)
        .unwrap_or_else(|| format!("ui-run-{}", Uuid::new_v4()));
    let relay_origin = caller
        .as_ref()
        .filter(|caller| payload.project_id.is_some() && caller.is_main())
        .and_then(|caller| {
            caller
                .root_conversation
                .as_deref()
                .or(caller.conversation.as_deref())
        });
    let conversation_id = payload
        .conversation_id
        .as_deref()
        .or(relay_origin)
        .unwrap_or("desktop");
    let mut overrides = if payload.project_id.is_some() {
        crate::run_overrides::resolve_project_run_overrides(
            &state,
            payload.profile_id,
            payload.model,
            payload.thinking_mode,
        )
        .await?
    } else {
        crate::run_overrides::resolve_run_overrides(
            &state,
            payload.profile_id,
            payload.model,
            payload.thinking_mode,
        )
        .await?
    };
    overrides.selected_skills = selected_skills;
    overrides.permission_policy = payload.permission_policy;
    let project_id = match payload.project_id.as_deref() {
        Some(project) => {
            Some(crate::project_store::resolve_project(state.pool().as_ref(), project).await?)
        }
        None => None,
    };
    let run = engine
        .start_run(
            agent.caller().as_ref(),
            RunStart {
                session_id: &session_id,
                conversation_id,
                message: &payload.message,
                project: project_id.as_deref(),
                overrides,
            },
        )
        .await?;
    Ok(Json(run))
}

pub async fn list_runs(
    Query(query): Query<RunsQuery>,
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let items = engine
        .list_runs(
            RunListFilter {
                kind: query.kind,
                state: query.state,
                source: query.source,
                session_id: query.session_id,
                conversation_id: query.conversation_id,
                reach: None,
                limit: query.limit.unwrap_or(50),
            },
            agent.caller().as_ref(),
        )
        .await?;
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
