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
    /// File to create or overwrite, relative to the workspace or absolute under it
    pub path: String,
    /// The whole new content of the file
    pub content: String,
}

pub struct FileWriteTool {
    /// The workspace root. All writes are restricted to this directory.
    workspace: PathBuf,
    states: Arc<FileStateStore>,
    /// Set in the app so a write in another bot's work area carries a heads-up.
    pool: Option<Arc<sqlx::SqlitePool>>,
    /// Relative paths of a bot without a workspace of its own start in the `work` folder.
    start_in_work: bool,
}

impl FileWriteTool {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            workspace,
            states,
            pool: None,
            start_in_work: false,
        }
    }

    /// Resolves relative paths from the workspace's `work` folder when the turn has no
    /// workspace of its own (`rushdino_common::init::WORK_DIR`).
    pub fn starting_in_work(mut self) -> Self {
        self.start_in_work = true;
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

    async fn with_area_warning(
        &self,
        ctx: &ToolContext,
        target: &std::path::Path,
        out: String,
    ) -> String {
        let Some(pool) = self.pool.clone() else {
            return out;
        };
        match crate::team_board::area_warning(
            pool,
            ctx.actor_or_main(),
            &target.display().to_string(),
        )
        .await
        {
            Some(warning) => format!("{out}\n\n{warning}"),
            None => out,
        }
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

    fn name(&self) -> &str {
        "write"
    }

    fn prompt_guide(&self) -> Option<&str> {
        Some("When no dedicated tool covers an authorized step, use `write` to create a small script in the current workspace and run it with `bash`. Pass URLs and other external inputs as data. Check the exit status and verify the output before using it.")
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("write", ToolCategory::Files)
    }

    fn description(&self) -> &str {
        "Create a file, or replace a whole text file you have read (refused if it changed \
         since your last read). Overwriting keeps the file's line endings and final newline \
         and returns a unified diff; prefer edit to change part of a file. Paths are relative \
         to the workspace or absolute under it. Example: {\"path\": \"notes/todo.md\", \
         \"content\": \"- ship the fix\\n\"}"
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let (base, effective_workspace) = self.base_and_root(ctx);

        let target = resolve_write_target(&effective_workspace, &base, &args.path)?;
        file_edit_ops::protect_runtime_config(&target, &self.workspace)?;

        // Checked last, after any approval wait, so the target is judged as it is when written.
        if ctx.workspace_fenced {
            crate::mission_folders::ensure_live(ctx.mission_id.as_deref())?;
            crate::mission_folders::check_write(&effective_workspace, &target)?;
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
        Ok(self.with_area_warning(ctx, &target, out).await)
    }
}

#[cfg(test)]
#[path = "file_write_tests.rs"]
mod tests;
