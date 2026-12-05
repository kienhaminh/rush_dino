use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::Value;

use rushdino_common::Result;

use crate::spaces::build::{git_status, project_files, BuildOverview};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct ProjectPathQuery {
    path: String,
}

/// The session branch's changes, pull request, checks and reviews, read from git and `gh`.
pub async fn get_session_git(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<git_status::GitStatus>> {
    Ok(Json(
        state
            .build_store()
            .session_git(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

/// The Overview block: running tasks, progress and the threads Dino named.
pub async fn get_session_overview(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<BuildOverview>> {
    Ok(Json(
        state
            .build_store()
            .overview(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

/// The project's files for the side panel's Files and Docs views.
pub async fn get_session_tree(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<project_files::FileTree>> {
    Ok(Json(
        state
            .build_store()
            .session_tree(state.runtime.agent_runtime().as_ref(), &id)
            .await?,
    ))
}

/// One file of the project, for the side panel's file viewer.
pub async fn get_session_file(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<Json<project_files::FileContent>> {
    Ok(Json(
        state
            .build_store()
            .session_file(state.runtime.agent_runtime().as_ref(), &id, &query.path)
            .await?,
    ))
}

/// Background processes started by the session's turns.
pub async fn get_session_processes(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .build_store()
            .session_processes(
                state.runtime.agent_runtime().as_ref(),
                state.runtime.background_processes(),
                &id,
            )
            .await?,
    ))
}

/// One file's diff on the session branch, for the side panel's diff view.
pub async fn get_session_diff(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ProjectPathQuery>,
    State(state): State<AppState>,
) -> Result<Json<project_files::FileDiff>> {
    Ok(Json(
        state
            .build_store()
            .session_diff(state.runtime.agent_runtime().as_ref(), &id, &query.path)
            .await?,
    ))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::spaces::build::{session_folder, BuildSession, BuildSessionStatus};

    fn sample_session(repo_path: &str, worktree_path: Option<&str>) -> BuildSession {
        BuildSession {
            id: "s1".to_owned(),
            title: "Demo".to_owned(),
            repo_id: Some("r1".to_owned()),
            project_name: Some("demo".to_owned()),
            repo_path: repo_path.to_owned(),
            base_branch: "main".to_owned(),
            branch_name: None,
            worktree_path: worktree_path.map(str::to_owned),
            conversation_id: "c1".to_owned(),
            mission_id: "m1".to_owned(),
            status: BuildSessionStatus::Intake,
            summary: String::new(),
            task_counts: Default::default(),
            pinned_at: None,
            active_run_id: None,
            active_run_state: None,
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            updated_at: "2026-01-01T00:00:00Z".to_owned(),
        }
    }

    #[test]
    fn session_folder_keeps_reading_project_checkout() {
        let with_wt = sample_session("/repo", Some("/repo/.worktrees/s1"));
        assert_eq!(session_folder(&with_wt), Path::new("/repo"));

        let without_wt = sample_session("/repo", None);
        assert_eq!(session_folder(&without_wt), Path::new("/repo"));
    }
}
