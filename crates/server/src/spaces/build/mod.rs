//! Domain queries, status transitions, and disk measurement for Space Build (`builtin:build`).

pub mod git_status;
pub mod project_files;
pub mod project_source;
mod repos;
mod sessions;
pub mod worktrees;

use chrono::{SecondsFormat, Utc};

use rushdino_common::{AppError, Result};

pub(crate) use repos::{
    delete_repo_row, detect_default_branch, find_repo_id_by_path, load_repo_by_id,
    register_repo_row, set_pin_row, update_repo_row,
};
pub use repos::{load_repos_with_meta, measure_repo_disk, BuildRepo};
pub(crate) use sessions::{
    advance_session_status_row, delete_session_row, insert_session_row, session_mission_id,
    session_worktree_in, touch_session_row,
};
pub use sessions::{
    get_session_detail, list_sessions_rows, load_session_by_id, measure_session_disk,
    update_session_row, BuildSession, BuildSessionStatus, BuildTaskCounts, UpdateSessionRequest,
};

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) async fn measure(paths: Vec<std::path::PathBuf>) -> Result<u64> {
    tokio::task::spawn_blocking(move || paths.iter().map(|path| worktrees::disk_usage(path)).sum())
        .await
        .map_err(|error| AppError::Agent(format!("disk measure failed: {error}")))
}
