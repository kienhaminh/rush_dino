use std::path::PathBuf;

use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_agent::delegation_worktrees;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{project_store, state::AppState};

async fn folder(state: &AppState, project: &str, folder: &str) -> Result<PathBuf> {
    let pool = state.pool();
    project_store::ensure_project(pool.as_ref(), project).await?;
    let folders = project_store::list_folders(pool.as_ref(), project).await?;
    folders
        .into_iter()
        .find(|item| item.id == folder)
        .map(|item| PathBuf::from(item.path))
        .ok_or_else(|| AppError::NotFound(format!("folder {folder} is not in this project")))
}

pub async fn list(
    State(state): State<AppState>,
    Path((project, folder_id)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let repo = folder(&state, &project, &folder_id).await?;
    let items = tokio::task::spawn_blocking(move || delegation_worktrees::list(&repo))
        .await
        .map_err(|e| AppError::Agent(format!("worktree listing failed: {e}")))??;
    Ok(Json(json!({ "items": items })))
}

pub async fn remove(
    State(state): State<AppState>,
    Path((project, folder_id, assignment)): Path<(String, String, String)>,
) -> Result<Json<Value>> {
    let repo = folder(&state, &project, &folder_id).await?;
    let removed = assignment.clone();
    tokio::task::spawn_blocking(move || {
        let matches: Vec<_> = delegation_worktrees::list(&repo)?
            .into_iter()
            .filter(|item| item.worktree.assignment_id == assignment)
            .collect();
        if matches.len() != 1 {
            return Err(AppError::NotFound(
                "assignment worktree not found or ambiguous".into(),
            ));
        }
        delegation_worktrees::remove(&repo, &matches[0].worktree.path)
    })
    .await
    .map_err(|e| AppError::Agent(format!("worktree removal failed: {e}")))??;
    Ok(Json(json!({ "assignment_id": removed, "removed": true })))
}

pub async fn gc(
    State(state): State<AppState>,
    Path((project, folder_id)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let repo = folder(&state, &project, &folder_id).await?;
    let removed = tokio::task::spawn_blocking(move || delegation_worktrees::gc(&repo))
        .await
        .map_err(|e| AppError::Agent(format!("worktree gc failed: {e}")))??;
    Ok(Json(json!({ "removed": removed })))
}
