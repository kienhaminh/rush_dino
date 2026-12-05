use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::routes::common::DeleteAck;
use crate::spaces::build::{BuildRepo, RegisterRepoRequest};
use crate::spaces::project_source;
use crate::state::AppState;

use super::PinRequest;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseFoldersQuery {
    pub path: Option<String>,
    pub show_hidden: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRepoRequest {
    pub name: String,
}

/// GET /api/spaces/build/folders — browse directories on the operator's machine.
pub async fn browse_folders(
    State(state): State<AppState>,
    Query(query): Query<BrowseFoldersQuery>,
) -> Result<Json<project_source::FolderBrowseResult>> {
    let runtime_home = state.config().data_dir.clone();
    let result = state
        .build_store()
        .browse_folders(
            &runtime_home,
            query.path,
            query.show_hidden.unwrap_or(false),
        )
        .await?;
    Ok(Json(result))
}

pub async fn list_repos(State(state): State<AppState>) -> Result<Json<Value>> {
    let items = state.build_store().list_repos().await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn register_repo(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRepoRequest>,
) -> Result<Json<BuildRepo>> {
    let runtime_home = state.config().data_dir.clone();
    Ok(Json(
        state
            .build_store()
            .register_repo(&runtime_home, payload)
            .await?,
    ))
}

pub async fn update_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateRepoRequest>,
) -> Result<Json<BuildRepo>> {
    Ok(Json(
        state.build_store().rename_repo(&id, &payload.name).await?,
    ))
}

/// Pins or unpins a project for the sidebar; `updated_at`, and so list order, stays as it is.
pub async fn pin_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PinRequest>,
) -> Result<Json<BuildRepo>> {
    Ok(Json(
        state.build_store().pin_repo(&id, payload.pinned).await?,
    ))
}

pub async fn delete_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    state
        .build_store()
        .delete_repo(state.runtime.background_processes(), &id)
        .await?;
    Ok(Json(DeleteAck::new(id)))
}

/// The operator confirms they checked the project's `.git` after a session that worked in the
/// folder itself was removed, so worktree sessions may start there again.
pub async fn review_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(state.build_store().review_repo(&id).await?))
}
