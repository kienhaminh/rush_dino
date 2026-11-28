use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    file_edit_ops,
    file_state::{session_key, FileStateStore},
    tool_registry::Tool,
    runtime_context::current_tool_execution_context,
};

pub struct FileWriteTool {
    /// The workspace root. All writes are restricted to this directory.
    workspace: PathBuf,
    states: Arc<FileStateStore>,
    guard: Option<Arc<crate::danger::Guard>>,
}

impl FileWriteTool {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            workspace,
            states,
            guard: None,
        }
    }

    pub fn with_guard(mut self, guard: Arc<crate::danger::Guard>) -> Self {
        self.guard = Some(guard);
        self
    }
}

fn resolve_write_target(workspace: &Path, path_str: &str) -> Result<PathBuf> {
    let canonical_workspace = workspace.canonicalize().map_err(AppError::Io)?;
    let input_path = Path::new(path_str);

    let mut target = if input_path.is_absolute() {
        PathBuf::new()
    } else {
        canonical_workspace.clone()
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
impl Tool for FileWriteTool {
    fn name(&self) -> &str {
        "write"
    }

    fn description(&self) -> &str {
        "Create a file, or replace a whole text file you have read (refused if it changed \
         since your last read). Overwriting keeps the file's line endings and final newline \
         and returns a unified diff; prefer edit to change part of a file. Paths are relative \
         to the workspace or absolute under it. Example: {\"path\": \"notes/todo.md\", \
         \"content\": \"- ship the fix\\n\"}"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "File to create or overwrite, relative to the workspace or absolute under it"
                },
                "content": {
                    "type": "string",
                    "description": "The whole new content of the file"
                }
            },
            "required": ["path", "content"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let path_str = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("missing required parameter 'path'".to_owned()))?;

        let content = args.get("content").and_then(Value::as_str).ok_or_else(|| {
            AppError::Validation("missing required parameter 'content'".to_owned())
        })?;

        let context = current_tool_execution_context();
        let effective_workspace = context
            .as_ref()
            .and_then(|ctx| ctx.workspace_override.clone())
            .unwrap_or_else(|| self.workspace.clone());

        let target = resolve_write_target(&effective_workspace, path_str)?;
        file_edit_ops::protect_runtime_config(&target, &self.workspace)?;
        file_edit_ops::check_core_file_size(&target, &self.workspace, content)?;
        if let Some(guard) = &self.guard {
            let chat = context.as_ref().and_then(crate::danger::Chat::of);
            let agent = context.as_ref().map_or("main", |ctx| ctx.actor_id.as_str());
            let oversight = context.as_ref().and_then(|ctx| ctx.oversight);
            guard
                .authorize_tool_action(
                    chat.as_ref(),
                    agent,
                    oversight,
                    &format!("write {}", target.display()),
                    "writes a file while this bot has approve oversight",
                )
                .await?;
        }

        // Checked last, after any approval wait, so the target is judged as it is when written.
        if context.as_ref().is_some_and(|ctx| ctx.workspace_fenced) {
            crate::mission_folders::ensure_live(
                context.as_ref().and_then(|ctx| ctx.mission_id.as_deref()),
            )?;
            crate::mission_folders::check_write(&effective_workspace, &target)?;
        }
        let changed = file_edit_ops::write_file(
            &self.states,
            &session_key(context.as_ref()),
            &target,
            path_str,
            content,
        )
        .await?;
        let path = changed.path.display();
        Ok(if changed.created {
            format!("Created {path} ({} lines).", content.lines().count())
        } else if changed.diff.is_empty() {
            format!("Wrote {path}; the content was already the same.")
        } else {
            format!("Overwrote {path}.\n{}", changed.diff)
        })
    }
}

#[cfg(test)]
#[path = "file_write_tests.rs"]
mod tests;
