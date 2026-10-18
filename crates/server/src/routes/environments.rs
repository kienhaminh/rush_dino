use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::{
    environments::{CreateRequest, ProxyRequest},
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

pub async fn list_environments(State(state): State<AppState>) -> Result<Json<Value>> {
    let items: Vec<Value> = state
        .environments
        .list()
        .await?
        .iter()
        .map(|record| state.environments.view(record))
        .collect();
    Ok(Json(json!({ "items": items })))
}

pub async fn create_environment(
    State(state): State<AppState>,
    Json(request): Json<CreateEnvironment>,
) -> Result<Json<Value>> {
    let record = state
        .environments
        .create(CreateRequest {
            project_id: request.project_id,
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
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let record = state.environments.get(&id).await?;
    Ok(Json(state.environments.view(&record)))
}

pub async fn start_environment(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let record = state.environments.start(&id).await?;
    Ok(Json(state.environments.view(&record)))
}

pub async fn stop_environment(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let record = state.environments.stop(&id).await?;
    Ok(Json(state.environments.view(&record)))
}

pub async fn remove_environment(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let record = state.environments.remove(&id).await?;
    Ok(Json(json!({
        "id": record.id,
        "removed": true,
        "branch": record.branch,
    })))
}

pub async fn environment_logs(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogsQuery>,
) -> Result<Json<Value>> {
    let text = state
        .environments
        .logs(&id, query.service.as_deref(), query.lines.unwrap_or(100))
        .await?;
    Ok(Json(json!({ "id": id, "text": text })))
}
