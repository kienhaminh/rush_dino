//! Operator-only Board queries and review decisions.
use crate::AppState;
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::tasks::{Task, TaskStore};
use rushdino_common::{AppError, Result};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum View {
    Questions,
    Board,
}

#[derive(Deserialize)]
pub struct TaskQuery {
    view: Option<View>,
    detail: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<Vec<Task>>> {
    let store = TaskStore::new(state.pool());
    let tasks = match query.view {
        Some(View::Questions) => store.attention(query.detail.as_deref()).await?,
        Some(View::Board) => store.board(query.detail.as_deref()).await?,
        None => store.list().await?,
    };
    Ok(Json(tasks))
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    revision: i64,
    decision: Decision,
    feedback: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Accept,
    RequestChanges,
}

pub async fn review(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ReviewRequest>,
) -> Result<Json<Task>> {
    let feedback = body
        .feedback
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (body.decision, feedback) {
        (Decision::RequestChanges, None) => {
            return Err(AppError::Validation(
                "Describe the changes you want.".into(),
            ));
        }
        (Decision::Accept, Some(_)) => {
            return Err(AppError::Validation(
                "Use request_changes to send feedback.".into(),
            ));
        }
        _ => {}
    }
    let task = TaskStore::new(state.pool())
        .review(&id, body.revision, None, feedback)
        .await?;
    rushdino_agent::engine::task_runtime::signal();
    Ok(Json(task))
}
