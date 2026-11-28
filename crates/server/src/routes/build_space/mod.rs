//! Routes for the Space Build (`builtin:build`) project folders and Main-led sessions.
//! Shared domain queries and types live in `crate::spaces::build`.

mod repos;
mod sessions;
mod workspace;

use serde::Deserialize;

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::spaces::build::{load_session_by_id, session_worktree_in, worktrees, BuildSession};
use crate::state::AppState;

pub use repos::{
    bootstrap_team, browse_folders, delete_repo, list_repos, pin_repo, register_repo, repo_disk,
    review_repo, update_repo, BrowseFoldersQuery, RegisterRepoRequest, UpdateRepoRequest,
};
pub use sessions::{
    create_session, delete_session, get_session, list_sessions, pin_session, send_session_message,
    session_disk, update_session, CreateSessionRequest, DeleteSessionQuery, ListSessionsQuery,
    SendSessionMessageRequest, SteeringInput,
};
pub use workspace::{
    get_session_diff, get_session_file, get_session_git, get_session_processes, get_session_raw,
    get_session_tree, ProjectPathQuery,
};

const BUILD_SPACE_ID: &str = "build";

#[derive(Debug, Deserialize)]
pub struct PinRequest {
    pub pinned: bool,
}

fn require_build_enabled(state: &AppState) -> Result<()> {
    let enabled = state
        .runtime
        .spaces()
        .is_some_and(|spaces| spaces.is_enabled(BUILD_SPACE_ID));
    if !enabled {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "space_disabled",
            message: "space `build` is off".into(),
        });
    }
    Ok(())
}

async fn load_session_row(state: &AppState, id: &str) -> Result<BuildSession> {
    load_session_by_id(&state.pool(), state.runtime.agent_runtime().as_ref(), id).await
}

async fn session_worktree(
    state: &AppState,
    session_id: &str,
) -> Result<
    Option<(
        std::path::PathBuf,
        worktrees::SessionWorktree,
        Option<String>,
    )>,
> {
    session_worktree_in(state.pool().as_ref(), session_id).await
}
