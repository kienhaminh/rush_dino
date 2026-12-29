use std::{
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{file_state::FileStateStore, tool_contract::ToolContext};
use rushdino_common::Result;

// The argument type distinguishes the edit and write TypedTool implementations.
pub struct FileMutation<Args> {
    args: PhantomData<fn() -> Args>,
    /// The workspace root. All writes are restricted to this directory unless `allow_absolute_paths` is enabled.
    pub(super) workspace: PathBuf,
    pub(super) states: Arc<FileStateStore>,
    /// Set in the app so pre-write checks warn when another bot is actively editing the same area.
    pool: Option<Arc<sqlx::SqlitePool>>,
    activity: Option<Arc<crate::tool_activity::ToolActivityLog>>,
    /// Relative paths of a bot without a workspace of its own start in the `work` folder.
    start_in_work: bool,
    /// Allow writing absolute / `~/` paths on the host when not workspace-fenced.
    pub(super) allow_absolute_paths: bool,
}

impl<Args> FileMutation<Args> {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            args: PhantomData,
            workspace,
            states,
            pool: None,
            activity: None,
            start_in_work: false,
            allow_absolute_paths: false,
        }
    }

    /// Resolves relative paths from the workspace's `work` folder when the turn has no
    /// workspace of its own (`rushdino_common::init::WORK_DIR`).
    pub fn starting_in_work(mut self) -> Self {
        self.start_in_work = true;
        self
    }

    /// Allows writing absolute / `~/` paths on the local host when the turn is not fenced.
    pub fn allowing_absolute_paths(mut self) -> Self {
        self.allow_absolute_paths = true;
        self
    }

    /// Where relative paths start and the root they must stay under.
    pub(super) fn base_and_root(&self, ctx: &ToolContext) -> (PathBuf, PathBuf) {
        match &ctx.workspace_override {
            Some(workspace) => (workspace.clone(), workspace.clone()),
            None if self.start_in_work => (
                rushdino_common::init::work_dir(&self.workspace),
                self.workspace.clone(),
            ),
            None => (self.workspace.clone(), self.workspace.clone()),
        }
    }

    pub fn with_pool(mut self, pool: Arc<sqlx::SqlitePool>) -> Self {
        self.pool = Some(pool);
        self
    }

    pub fn with_activity(mut self, activity: Arc<crate::tool_activity::ToolActivityLog>) -> Self {
        self.activity = Some(activity);
        self
    }

    pub(super) async fn before_write(
        &self,
        ctx: &ToolContext,
        target: &Path,
        workspace_root: &Path,
    ) -> Result<Option<String>> {
        if let Some(folder) = target.parent() {
            crate::checkpoint::before_tool_change(ctx, folder).await;
        }
        // Check again at write time, after any approval or checkpoint wait.
        if ctx.is_workspace_fenced() {
            crate::space_binding::ensure_live(ctx.mission_id.as_deref())?;
            crate::space_binding::check_write(workspace_root, target)?;
        }
        Ok(self.check_pre_write_area(ctx, target, workspace_root).await)
    }

    async fn check_pre_write_area(
        &self,
        ctx: &ToolContext,
        target: &Path,
        workspace_root: &Path,
    ) -> Option<String> {
        let activity = self.activity.as_deref()?;
        let run_key = ctx
            .run_id
            .as_deref()
            .or(ctx.conversation_id.as_deref())
            .unwrap_or("default");
        let conflict =
            activity.check_pre_write_conflict(run_key, ctx.actor(), target, workspace_root)?;
        let slug = crate::bot_identity::bot_slug(self.pool.as_deref(), &conflict.bot_id).await;
        let scope = if conflict.same_file {
            "same file"
        } else {
            "same directory"
        };
        Some(format!(
            "Heads-up (not written yet): @{slug} is actively working on {} ({}, {scope}). \
             Coordinate via `message_bot` or `group_chat` to avoid overlap, or re-run this call \
             if you've already agreed to proceed.",
            conflict.path, conflict.tool
        ))
    }
}

pub(super) fn expand_user_path(raw: &str) -> String {
    if raw == "~" || raw.starts_with("~/") {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            let home_path = PathBuf::from(home);
            if raw == "~" {
                return home_path.to_string_lossy().into_owned();
            }
            return home_path
                .join(raw.trim_start_matches("~/"))
                .to_string_lossy()
                .into_owned();
        }
    }
    raw.to_owned()
}
