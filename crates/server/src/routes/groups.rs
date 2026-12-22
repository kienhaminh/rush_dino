//! Signed operator endpoints. A bot's identity only comes from its own tool context.
use crate::{
    agent_workspace_service::{dispatch_board_task, validate_assigned_agent},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::{
    groups::{CreateGroup, Group, GroupMessage, Groups, PostMessage, UpdateGroup},
    team_hierarchy::OPERATOR,
    AgentMessageStore, BotTask, BotTaskStore, CreateBotTaskInput,
};
use rushdino_common::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) fn groups(state: &AppState) -> Groups {
    state.engine_opt().map_or_else(
        || Groups::new(Arc::new(AgentMessageStore::new(state.pool()))),
        |engine| engine.groups(),
    )
}

#[derive(Deserialize)]
pub struct Page {
    before: Option<i64>,
    limit: Option<i64>,
}

pub async fn list(State(state): State<AppState>) -> Result<Json<Value>> {
    Ok(Json(json!({"items":groups(&state).list(OPERATOR).await?})))
}
pub async fn create(
    State(state): State<AppState>,
    Json(req): Json<CreateGroup>,
) -> Result<Json<Group>> {
    Ok(Json(groups(&state).create(OPERATOR, req).await?))
}
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(page): Query<Page>,
) -> Result<Json<Value>> {
    Ok(Json(
        groups(&state)
            .detail(OPERATOR, &id, page.before, page.limit.unwrap_or(80))
            .await?,
    ))
}
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateGroup>,
) -> Result<Json<Group>> {
    Ok(Json(groups(&state).update(OPERATOR, &id, req).await?))
}
pub async fn post(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<PostMessage>,
) -> Result<Json<GroupMessage>> {
    Ok(Json(groups(&state).post(OPERATOR, &id, req).await?))
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct TaskRequest {
    title: String,
    #[serde(default)]
    description: String,
    assignee: Option<String>,
}
pub async fn create_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<TaskRequest>,
) -> Result<Json<BotTask>> {
    let assigned_agent = match req.assignee {
        Some(agent) => Some(validate_assigned_agent(&state, &agent).await?),
        None => None,
    };
    let store = BotTaskStore::new(state.pool());
    let task = store
        .create_in_group(
            CreateBotTaskInput {
                title: req.title,
                description: req.description,
                assigned_agent,
                ..Default::default()
            },
            Some(&id),
        )
        .await?;
    if task.assigned_agent.is_none() {
        super::bot_tasks::operator_touched(&state, None).await?;
        return Ok(Json(task));
    }
    // A card with an owner starts at once.
    dispatch_board_task(&state, &task.id, None).await?;
    let task = store.get(&task.id).await?.unwrap_or(task);
    Ok(Json(task))
}

/// Stops every bot working in the group.
pub async fn stop(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>> {
    let runs = groups(&state).stop(&id).await?;
    for run in &runs {
        // A run that ended meanwhile needs no stopping.
        if let Err(error) = crate::run_operations::abort_http_run(&state.runtime, run).await {
            tracing::debug!(%error, %run, "group run was already over");
        }
    }
    Ok(Json(json!({ "stopped": runs.len() })))
}
