use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use crate::{
    file_edit_ops,
    file_state::{session_key, FileStateStore},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
pub struct FileWriteArgs {
    /// File to create or overwrite, inside the server workspace
    pub path: String,
    /// The whole new content of the file
    pub content: String,
    /// Optional revision token returned by `read` when overwriting a local client file
    #[serde(default, alias = "expectedRevision")]
    pub expected_revision: Option<String>,
}

pub struct FileWriteTool {
    /// The workspace root. All writes are restricted to this directory unless `allow_absolute_paths` is enabled.
    workspace: PathBuf,
    states: Arc<FileStateStore>,
    /// Set in the app so pre-write checks warn when another bot is actively editing the same area.
    pool: Option<Arc<sqlx::SqlitePool>>,
    activity: Option<Arc<crate::tool_activity::ToolActivityLog>>,
    /// Relative paths of a bot without a workspace of its own start in the `work` folder.
    start_in_work: bool,
    /// Allow writing absolute / `~/` paths on the host when not workspace-fenced.
    allow_absolute_paths: bool,
}

impl FileWriteTool {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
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
    fn base_and_root(&self, ctx: &ToolContext) -> (PathBuf, PathBuf) {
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

    async fn check_pre_write_area(
        &self,
        ctx: &ToolContext,
        target: &std::path::Path,
        workspace_root: &std::path::Path,
    ) -> Option<String> {
        let activity = self.activity.as_deref()?;
        let run_key = ctx
            .run_id
            .as_deref()
            .or(ctx.conversation_id.as_deref())
            .unwrap_or("default");
        let conflict = activity.check_pre_write_conflict(
            run_key,
            ctx.actor_or_main(),
            target,
            workspace_root,
        )?;
        let slug = crate::team::live_state::bot_slug(self.pool.as_deref(), &conflict.bot_id).await;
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

/// The file `path_str` names: relative to `base`, and under `workspace` either way.
fn resolve_write_target(workspace: &Path, base: &Path, path_str: &str) -> Result<PathBuf> {
    let canonical_workspace = workspace.canonicalize().map_err(AppError::Io)?;
    let canonical_base = base.canonicalize().map_err(AppError::Io)?;
    let input_path = Path::new(path_str);

    let mut target = if input_path.is_absolute() {
        PathBuf::new()
    } else {
        canonical_base
    };

    for component in input_path.components() {
        match component {
            Component::Prefix(prefix) => target.push(prefix.as_os_str()),
            Component::RootDir => target.push(component.as_os_str()),
            Component::CurDir => {}
            Component::Normal(segment) => target.push(segment),
            Component::ParentDir => {
                if input_path.is_absolute() {
                    if !target.pop() {
                        return Err(AppError::Validation(
                            "invalid path: path traversal attempt detected".to_owned(),
                        ));
                    }
                } else if target == canonical_workspace || !target.pop() {
                    return Err(AppError::Validation(
                        "invalid path: path traversal attempt detected".to_owned(),
                    ));
                }
            }
        }
    }

    let target = canonicalize_existing_prefix(&target)?;

    if !target.starts_with(&canonical_workspace) {
        return Err(AppError::Validation(format!(
            "invalid path: path is not under an allowed root: {}",
            target.display()
        )));
    }

    Ok(target)
}

/// Resolves symlinks in the deepest existing ancestor of a lexically normalized
/// path, so the result is comparable with the canonical workspace.
fn canonicalize_existing_prefix(path: &Path) -> Result<PathBuf> {
    let mut existing = path;
    let mut missing = Vec::new();
    loop {
        match existing.canonicalize() {
            Ok(mut resolved) => {
                resolved.extend(missing.iter().rev());
                return Ok(resolved);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if existing.symlink_metadata().is_ok() {
                    return Err(AppError::Validation(format!(
                        "invalid path: dangling symlink: {}",
                        existing.display()
                    )));
                }
                let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
                    return Err(AppError::Io(err));
                };
                missing.push(name);
                existing = parent;
            }
            Err(err) => return Err(AppError::Io(err)),
        }
    }
}

#[async_trait]
impl TypedTool for FileWriteTool {
    type Args = FileWriteArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::WRITE;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Files)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let (base, effective_workspace) = self.base_and_root(ctx);
        let expanded = expand_user_path(&args.path);
        let raw_path = Path::new(&expanded);

        let fenced = ctx.is_workspace_fenced();
        let target = if self.allow_absolute_paths && !fenced && raw_path.is_absolute() {
            let mut normalized = PathBuf::new();
            for component in raw_path.components() {
                match component {
                    Component::Prefix(p) => normalized.push(p.as_os_str()),
                    Component::RootDir => normalized.push(component.as_os_str()),
                    Component::CurDir => {}
                    Component::Normal(s) => normalized.push(s),
                    Component::ParentDir => {
                        if !normalized.pop() {
                            return Err(AppError::Validation(
                                "invalid path: path traversal attempt detected".to_owned(),
                            ));
                        }
                    }
                }
            }
            let resolved = canonicalize_existing_prefix(&normalized)?;
            file_edit_ops::check_unrestricted_write_allowed(&resolved, &self.workspace)?;
            resolved
        } else {
            let target = resolve_write_target(&effective_workspace, &base, &args.path)?;
            file_edit_ops::protect_runtime_config(&target, &self.workspace)?;
            target
        };

        if let Some(folder) = target.parent() {
            crate::checkpoint::before_tool_change(ctx, folder).await;
        }
        // Check again at write time, after any approval or checkpoint wait.
        if fenced {
            crate::space_binding::ensure_live(ctx.mission_id.as_deref())?;
            crate::space_binding::check_write(&effective_workspace, &target)?;
        }
        if let Some(warning) = self
            .check_pre_write_area(ctx, &target, &effective_workspace)
            .await
        {
            return Ok(warning);
        }
        let changed = file_edit_ops::write_file(
            &self.states,
            &session_key(Some(ctx)),
            &target,
            &args.path,
            &args.content,
        )
        .await?;
        let path = changed.path.display();
        let out = if changed.created {
            format!("Created {path} ({} lines).", args.content.lines().count())
        } else if changed.diff.is_empty() {
            format!("Wrote {path}; the content was already the same.")
        } else {
            format!("Overwrote {path}.\n{}", changed.diff)
        };
        Ok(out)
    }
}

fn expand_user_path(raw: &str) -> String {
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

#[cfg(test)]
#[path = "file_write_tests.rs"]
mod tests;
