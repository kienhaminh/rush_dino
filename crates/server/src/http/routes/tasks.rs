//! REST endpoints for the shared team task queue (`/api/tasks`).
use axum::{
    Json,
    extract::{Path, Query, State},
};
use rushdino_agent::task::{NewTask, TaskPriority, TaskQuery, TaskStatus, TaskUpdate};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListTasksQuery {
    pub status: Option<TaskStatus>,
    #[serde(alias = "assigned_to")]
    pub assigned_to: Option<String>,
    #[serde(alias = "created_by")]
    pub created_by: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateTaskRequest {
    pub title: String,
    pub scope: String,
    #[serde(default, alias = "acceptance_criteria")]
    pub acceptance_criteria: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, alias = "depends_on")]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub resources: Vec<String>,
    #[serde(default)]
    pub priority: TaskPriority,
    #[serde(default, alias = "created_by")]
    pub created_by: Option<String>,
    #[serde(default, alias = "assigned_to")]
    pub assigned_to: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateTaskRequest {
    pub title: Option<String>,
    pub scope: Option<String>,
    #[serde(default, alias = "acceptance_criteria")]
    pub acceptance_criteria: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default, alias = "depends_on")]
    pub depends_on: Option<Vec<String>>,
    #[serde(default)]
    pub resources: Option<Vec<String>>,
    #[serde(default)]
    pub priority: Option<TaskPriority>,
    #[serde(default, alias = "assigned_to")]
    pub assigned_to: Option<Option<String>>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(params): Query<ListTasksQuery>,
) -> Result<Json<Value>> {
    let items = state
        .tasks
        .list(TaskQuery {
            status: params.status,
            assigned_to: params.assigned_to,
            created_by: params.created_by,
            limit: params.limit,
        })
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let task = state
        .tasks
        .get(&id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("task '{id}' not found")))?;
    Ok(Json(serde_json::to_value(task).unwrap_or_default()))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    Json(payload): Json<CreateTaskRequest>,
) -> Result<Json<Value>> {
    let created_by = payload
        .created_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("user")
        .to_owned();
    let task = state
        .tasks
        .create(NewTask {
            title: payload.title,
            scope: payload.scope,
            acceptance_criteria: payload.acceptance_criteria,
            tags: payload.tags,
            priority: payload.priority,
            created_by,
            assigned_to: payload.assigned_to,
            depends_on: payload.depends_on,
            resources: payload.resources,
        })
        .await?;
    state.task_dispatcher.wake();
    Ok(Json(serde_json::to_value(task).unwrap_or_default()))
}

pub(crate) async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateTaskRequest>,
) -> Result<Json<Value>> {
    let updated = state
        .tasks
        .update(
            &id,
            TaskUpdate {
                title: payload.title,
                scope: payload.scope,
                acceptance_criteria: payload.acceptance_criteria,
                tags: payload.tags,
                priority: payload.priority,
                assigned_to: payload.assigned_to,
                depends_on: payload.depends_on,
                resources: payload.resources,
            },
        )
        .await?;
    state.task_dispatcher.wake();
    Ok(Json(serde_json::to_value(updated).unwrap_or_default()))
}

pub(crate) async fn cancel(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    state.task_dispatcher.cancel_running(&id);
    let cancelled = state.tasks.cancel(&id).await?;
    Ok(Json(serde_json::to_value(cancelled).unwrap_or_default()))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    state.task_dispatcher.cancel_running(&id);
    state.tasks.delete(&id).await?;
    Ok(Json(json!({ "id": id, "deleted": true })))
}
