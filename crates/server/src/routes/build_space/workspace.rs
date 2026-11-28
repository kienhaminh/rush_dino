use std::path::Path;

use axum::{
    extract::{Path as AxumPath, Query, State},
    http::header,
    response::IntoResponse,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::spaces::build::{git_status, project_files, worktrees, BuildSession};
use crate::state::AppState;

use super::{load_session_row, require_build_enabled, session_worktree};

#[derive(Debug, Deserialize)]
pub struct ProjectPathQuery {
    path: String,
}

/// The folder the inspector and side panel read for a session: today the project folder. When
/// sessions get their own work folder, this is the one place that picks it.
fn session_folder(session: &BuildSession) -> &Path {
    Path::new(&session.repo_path)
}

/// Brings a worktree session's branch into the project so git reads there see its commits; best
/// effort, since the inspector shows whatever the project then holds.
async fn sync_session_branch(state: &AppState, session: &BuildSession) -> Result<()> {
    let Some((project, worktree, Some(branch))) = session_worktree(state, &session.id).await?
    else {
        return Ok(());
    };
    let _ =
        tokio::task::spawn_blocking(move || worktrees::sync_branch(&project, &worktree, &branch))
            .await;
    Ok(())
}

/// The session branch's changes, pull request, checks and reviews, read from git and `gh`.
pub async fn get_session_git(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<git_status::GitStatus>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    sync_session_branch(&state, &session).await?;
    let status = git_status::read(
        session_folder(&session),
        &session.base_branch,
        session.branch_name.as_deref(),
    )
    .await;
    Ok(Json(status))
}

/// The project's files for the side panel's Files and Docs views.
pub async fn get_session_tree(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<project_files::FileTree>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    Ok(Json(
        project_files::list_files(session_folder(&session)).await?,
    ))
}

/// One file of the project, for the side panel's file viewer.
pub async fn get_session_file(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<Json<project_files::FileContent>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    Ok(Json(
        project_files::read_file(session_folder(&session), &query.path).await?,
    ))
}

/// One raster image from the session folder, for the side panel's image viewer.
pub async fn get_session_raw(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<impl IntoResponse> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let image = project_files::read_image(session_folder(&session), &query.path).await?;
    Ok((
        [
            (header::CONTENT_TYPE, image.content_type),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_DISPOSITION, "inline"),
            (header::CONTENT_SECURITY_POLICY, "sandbox"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        image.bytes,
    ))
}

/// Background processes started by the session's turns.
pub async fn get_session_processes(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let items = state
        .runtime
        .background_processes()
        .list_mission(&session.mission_id);
    Ok(Json(json!({ "items": items })))
}

/// One file's diff on the session branch, for the side panel's diff view.
pub async fn get_session_diff(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<Json<project_files::FileDiff>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let branch = session
        .branch_name
        .as_deref()
        .ok_or_else(|| AppError::Validation("this session has no branch to compare".into()))?;
    sync_session_branch(&state, &session).await?;
    Ok(Json(
        project_files::file_diff(
            session_folder(&session),
            &session.base_branch,
            branch,
            &query.path,
        )
        .await?,
    ))
}
