//! Signed operator endpoints. A bot's identity only comes from its own tool context.
use crate::{agent_workspace_service::validate_assigned_agent, state::AppState};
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

fn groups(state: &AppState) -> Groups {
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
    let task = BotTaskStore::new(state.pool())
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
    super::bot_tasks::operator_touched(&state, task.assigned_agent.as_deref()).await?;
    Ok(Json(task))
}
