//! Routes for the Space Build (`builtin:build`) project folders and Main-led sessions.
//! Shared domain queries and types live in `crate::spaces::build`.

mod repos;
mod sessions;
mod workspace;

use serde::Deserialize;

pub use repos::{
    browse_folders, delete_repo, list_repos, pin_repo, register_repo, review_repo, update_repo,
};
pub use sessions::{
    create_session, delete_session, get_session, list_sessions, pin_session, send_session_message,
    session_disk, update_session,
};
pub use workspace::{
    get_session_diff, get_session_file, get_session_git, get_session_overview,
    get_session_processes, get_session_tree,
};

#[derive(Debug, Deserialize)]
pub struct PinRequest {
    pub pinned: bool,
}
