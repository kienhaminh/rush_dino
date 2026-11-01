use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::caller;
use rushdino_common::Result;

use crate::{
    environments::{CreateRequest, EnvironmentRecord, HandoffAction, ProxyRequest},
    state::AppState,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateEnvironment {
    pub project_id: String,
    #[serde(default)]
    pub folder_id: Option<String>,
    /// Commit, branch or tag to start from; defaults to the repository's `HEAD`.
    #[serde(default)]
    pub base: Option<String>,
    /// `auto`, `shared` or `dedicated`; overrides the declaration's `[access] proxy`.
    #[serde(default)]
    pub proxy: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LogsQuery {
    pub service: Option<String>,
    pub lines: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListQuery {
    /// Only the environments this Task's Workflows created.
    pub task_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    /// `pull_request`, `merge` or `discard`.
    pub action: String,
    /// The branch to merge into or open the pull request against, when the environment has
    /// none recorded or the operator picks another.
    #[serde(default)]
    pub base: Option<String>,
    /// With `discard`: also delete the branch, which must be merged.
    #[serde(default)]
    pub delete_branch: bool,
}

/// The environment `id`, when `agent` sees its Project (Main in a Project sees only that one's).
async fn visible(
    state: &AppState,
    agent: &crate::routes::RequestCaller,
    id: &str,
) -> Result<EnvironmentRecord> {
    let record = state.environments.get(id).await?;
    caller::ensure_sees(
        agent.caller().as_ref(),
        Some(&record.project_id),
        "environment",
    )?;
    Ok(record)
}

pub async fn list_environments(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>> {
    let records = match &query.task_id {
        Some(task_id) => state.environments.list_for_task(task_id).await?,
        None => state.environments.list().await?,
    };
    let caller = agent.caller();
    let items: Vec<Value> = records
        .iter()
        .filter(|record| caller::sees(caller.as_ref(), Some(&record.project_id)))
        .map(|record| state.environments.view(record))
        .collect();
    Ok(Json(json!({ "items": items })))
}

pub async fn create_environment(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(request): Json<CreateEnvironment>,
) -> Result<Json<Value>> {
    let project_id = caller::bind_project(agent.caller().as_ref(), Some(&request.project_id))?
        .unwrap_or(request.project_id);
    let record = state
        .environments
        .create(CreateRequest {
            project_id,
            folder_id: request.folder_id,
            base: request.base,
            owner: Default::default(),
            proxy: request
                .proxy
                .as_deref()
                .map(ProxyRequest::parse)
                .transpose()?,
        })
        .await?;
    Ok(Json(state.environments.view(&record)))
}

pub async fn get_environment(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let record = visible(&state, &agent, &id).await?;
    Ok(Json(state.environments.view(&record)))
}

pub async fn start_environment(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    visible(&state, &agent, &id).await?;
    let record = state.environments.start(&id).await?;
    Ok(Json(state.environments.view(&record)))
}

pub async fn stop_environment(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    visible(&state, &agent, &id).await?;
    let record = state.environments.stop(&id).await?;
    Ok(Json(state.environments.view(&record)))
}

pub async fn remove_environment(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    visible(&state, &agent, &id).await?;
    let record = state.environments.remove(&id).await?;
    Ok(Json(json!({
        "id": record.id,
        "removed": true,
        "branch": record.branch,
    })))
}

pub async fn environment_logs(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Path(id): Path<String>,
    Query(query): Query<LogsQuery>,
) -> Result<Json<Value>> {
    visible(&state, &agent, &id).await?;
    let text = state
        .environments
        .logs(&id, query.service.as_deref(), query.lines.unwrap_or(100))
        .await?;
    Ok(Json(json!({ "id": id, "text": text })))
}

pub async fn handoff_preflight(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let preflight = state.environments.preflight(&id).await?;
    Ok(Json(serde_json::to_value(preflight).unwrap_or_default()))
}

/// Operator only: there is no `environment.handoff` command for agents to call.
pub async fn hand_off_environment(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<Handoff>,
) -> Result<Json<Value>> {
    let action = match request.action.as_str() {
        "pull_request" => HandoffAction::PullRequest,
        "merge" => HandoffAction::Merge,
        "discard" => HandoffAction::Discard {
            delete_branch: request.delete_branch,
        },
        other => {
            return Err(rushdino_common::AppError::Validation(format!(
                "action {other:?} is not pull_request, merge or discard"
            )))
        }
    };
    let (record, outcome) = state
        .environments
        .handoff(&id, action, request.base.as_deref())
        .await?;
    Ok(Json(json!({
        "environment": state.environments.view(&record),
        "outcome": outcome,
    })))
}
