//! Operator-only read model. Task changes always come from the originating chat.
use crate::AppState;
use axum::{
    extract::{Query, State},
    Json,
};
use rushdino_agent::tasks::{Task, TaskStore};
use rushdino_common::Result;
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
        Some(View::Questions) => store.desktop_questions().await?,
        Some(View::Board) => store.board(query.detail.as_deref()).await?,
        None => store.list().await?,
    };
    Ok(Json(tasks))
}
