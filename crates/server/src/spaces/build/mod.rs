//! Domain queries, status transitions, and disk measurement for Space Build (`builtin:build`).

pub mod git_status;
pub mod project_files;
mod repos;
mod sessions;
mod threads;
pub mod worktrees;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use rushdino_agent::{background_processes::BackgroundProcesses, AgentRuntime};
use rushdino_common::{AppError, Result};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::{runtime_state::RuntimeState, spaces::project_source};

pub(crate) use super::{current_git_branch as detect_default_branch, now_iso};
pub(crate) use repos::{
    browse_folders_in, delete_repo_row, load_repo_by_id, register_repo_from_request,
    review_repo_by_id, set_pin_row, update_repo_row,
};
pub use repos::{load_repos_with_meta, measure_repo_disk, BuildRepo, RegisterRepoRequest};
pub(crate) use sessions::{
    create_build_session, read_session_diff, read_session_file, read_session_tree,
    send_build_session_message, list_session_processes,
};
#[cfg(test)]
pub(crate) use sessions::{session_folder, BuildSessionStatus};
pub use sessions::{
    delete_session_and_worktree, get_session_detail, list_sessions_rows, load_session_by_id,
    measure_session_disk, read_session_git_status, update_session_row, BuildSession,
    CreateSessionRequest, SendSessionMessageRequest, UpdateSessionRequest,
};
pub use threads::{
    create_thread, delete_thread, load_overview, update_thread, BuildOverview, ThreadAuthor,
    ThreadChange,
};

#[derive(Clone)]
pub(crate) struct BuildStore {
    pool: Arc<SqlitePool>,
}

impl BuildStore {
    pub(crate) fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        self.pool.as_ref()
    }

    pub(crate) async fn browse_folders(
        &self,
        runtime_home: &Path,
        path: Option<String>,
        show_hidden: bool,
    ) -> Result<project_source::FolderBrowseResult> {
        browse_folders_in(runtime_home, path, show_hidden).await
    }

    pub(crate) async fn list_repos(&self) -> Result<Vec<BuildRepo>> {
        load_repos_with_meta(self.pool(), None).await
    }

    pub(crate) async fn register_repo(
        &self,
        runtime_home: &Path,
        payload: RegisterRepoRequest,
    ) -> Result<BuildRepo> {
        register_repo_from_request(self.pool(), runtime_home, payload).await
    }

    pub(crate) async fn rename_repo(&self, id: &str, name: &str) -> Result<BuildRepo> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::Validation("project name is required".into()));
        }
        update_repo_row(self.pool(), id, name).await
    }

    pub(crate) async fn delete_repo(
        &self,
        background_processes: &BackgroundProcesses,
        id: &str,
    ) -> Result<()> {
        delete_repo_row(self.pool(), background_processes, id).await
    }

    pub(crate) async fn review_repo(&self, id: &str) -> Result<Value> {
        review_repo_by_id(self.pool(), id).await
    }

    pub(crate) async fn pin_repo(&self, id: &str, pinned: bool) -> Result<BuildRepo> {
        set_pin_row(self.pool(), "build_repos", id, pinned).await?;
        load_repo_by_id(self.pool(), id).await
    }

    pub(crate) async fn repo_disk(&self, id: &str) -> Result<Value> {
        measure_repo_disk(self.pool(), id).await
    }

    pub(crate) async fn list_sessions(
        &self,
        runtime: &AgentRuntime,
        status: Option<&str>,
        repo_id: Option<&str>,
    ) -> Result<Vec<BuildSession>> {
        list_sessions_rows(&self.pool, runtime, status, repo_id).await
    }

    pub(crate) async fn create_session(
        &self,
        runtime: &RuntimeState,
        operator_id: &str,
        payload: CreateSessionRequest,
    ) -> Result<BuildSession> {
        create_build_session(runtime, operator_id, payload).await
    }

    pub(crate) async fn get_session(&self, runtime: &AgentRuntime, id: &str) -> Result<Value> {
        get_session_detail(&self.pool, runtime, id).await
    }

    pub(crate) async fn load_session(
        &self,
        runtime: &AgentRuntime,
        id: &str,
    ) -> Result<BuildSession> {
        load_session_by_id(&self.pool, runtime, id).await
    }

    pub(crate) async fn update_session(
        &self,
        runtime: &AgentRuntime,
        id: &str,
        req: UpdateSessionRequest,
    ) -> Result<BuildSession> {
        update_session_row(&self.pool, runtime, id, req).await
    }

    pub(crate) async fn send_session_message(
        &self,
        runtime: &RuntimeState,
        operator_id: &str,
        id: &str,
        payload: SendSessionMessageRequest,
    ) -> Result<Value> {
        send_build_session_message(runtime, operator_id, id, payload).await
    }

    pub(crate) async fn pin_session(
        &self,
        runtime: &AgentRuntime,
        id: &str,
        pinned: bool,
    ) -> Result<BuildSession> {
        set_pin_row(self.pool(), "build_sessions", id, pinned).await?;
        load_session_by_id(&self.pool, runtime, id).await
    }

    pub(crate) async fn delete_session(
        &self,
        background_processes: &BackgroundProcesses,
        id: &str,
        force: bool,
    ) -> Result<()> {
        delete_session_and_worktree(self.pool(), background_processes, id, force).await
    }

    pub(crate) async fn session_git(
        &self,
        runtime: &AgentRuntime,
        id: &str,
    ) -> Result<git_status::GitStatus> {
        read_session_git_status(&self.pool, runtime, id).await
    }

    pub(crate) async fn session_tree(
        &self,
        runtime: &AgentRuntime,
        id: &str,
    ) -> Result<project_files::FileTree> {
        read_session_tree(&self.pool, runtime, id).await
    }

    pub(crate) async fn session_file(
        &self,
        runtime: &AgentRuntime,
        id: &str,
        path: &str,
    ) -> Result<project_files::FileContent> {
        read_session_file(&self.pool, runtime, id, path).await
    }

    pub(crate) async fn session_processes(
        &self,
        runtime: &AgentRuntime,
        background_processes: &BackgroundProcesses,
        id: &str,
    ) -> Result<Value> {
        list_session_processes(&self.pool, runtime, background_processes, id).await
    }

    pub(crate) async fn session_diff(
        &self,
        runtime: &AgentRuntime,
        id: &str,
        path: &str,
    ) -> Result<project_files::FileDiff> {
        read_session_diff(&self.pool, runtime, id, path).await
    }

    pub(crate) async fn session_disk(
        &self,
        runtime: &AgentRuntime,
        id: &str,
    ) -> Result<Value> {
        measure_session_disk(&self.pool, runtime, id).await
    }

    pub(crate) async fn overview(&self, runtime: &AgentRuntime, id: &str) -> Result<BuildOverview> {
        load_overview(&self.pool, runtime, id).await
    }

    pub(crate) async fn create_thread(
        &self,
        session: &BuildSession,
        author: ThreadAuthor<'_>,
        name: &str,
        description: &str,
    ) -> Result<threads::BuildThread> {
        create_thread(self.pool(), session, author, name, description).await
    }

    pub(crate) async fn update_thread(
        &self,
        session: &BuildSession,
        author: ThreadAuthor<'_>,
        thread_id: &str,
        change: ThreadChange,
    ) -> Result<threads::BuildThread> {
        update_thread(self.pool(), session, author, thread_id, change).await
    }

    pub(crate) async fn delete_thread(
        &self,
        session: &BuildSession,
        author: ThreadAuthor<'_>,
        thread_id: &str,
    ) -> Result<()> {
        delete_thread(self.pool(), session, author, thread_id).await
    }
}

pub(crate) async fn measure(paths: Vec<PathBuf>) -> Result<u64> {
    tokio::task::spawn_blocking(move || paths.iter().map(|path| worktrees::disk_usage(path)).sum())
        .await
        .map_err(|error| AppError::Agent(format!("disk measure failed: {error}")))
}
