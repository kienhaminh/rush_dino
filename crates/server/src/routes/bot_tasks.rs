use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{BotTask, BotTaskStatus, BotTaskStore, CreateBotTaskInput, UpdateBotTaskInput};
use rushdino_common::{AppError, Result};

use crate::{
    agent_workspace_service::{dispatch_board_task, validate_assigned_agent},
    routes::common::DeleteAck,
    state::AppState,
};

#[derive(Debug, Default, Deserialize)]
pub struct ListTasksQuery {
    pub status: Option<String>,
    pub agent: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DispatchTaskRequest {
    pub agent_id: Option<String>,
}

pub async fn list_tasks(
    State(state): State<AppState>,
    Query(query): Query<ListTasksQuery>,
) -> Result<Json<Value>> {
    let status = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(BotTaskStatus::parse)
        .transpose()?;
    let store = BotTaskStore::new(state.pool());
    let items = store
        .list(status, query.agent.as_deref(), query.q.as_deref())
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_task(
    State(state): State<AppState>,
    Json(payload): Json<CreateBotTaskInput>,
) -> Result<Json<BotTask>> {
    validate_assigned_agent(&state, payload.assigned_agent.as_deref()).await?;
    let store = BotTaskStore::new(state.pool());
    Ok(Json(store.create(payload).await?))
}

pub async fn get_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<BotTask>> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {id}")))?;
    Ok(Json(task))
}

pub async fn update_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateBotTaskInput>,
) -> Result<Json<BotTask>> {
    validate_assigned_agent(&state, payload.assigned_agent.as_deref()).await?;
    let store = BotTaskStore::new(state.pool());
    Ok(Json(store.update(&id, payload).await?))
}

pub async fn delete_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    let store = BotTaskStore::new(state.pool());
    if !store.delete(&id).await? {
        return Err(AppError::NotFound(format!("unknown task: {id}")));
    }
    Ok(Json(DeleteAck::new(id)))
}

pub async fn dispatch_task(
    Path(id): Path<String>,
    State(state): State<AppState>,
    payload: Option<Json<DispatchTaskRequest>>,
) -> Result<Json<Value>> {
    let body = payload.map(|Json(v)| v).unwrap_or_default();
    Ok(Json(
        dispatch_board_task(&state, &id, body.agent_id.as_deref()).await?,
    ))
}
