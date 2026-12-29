use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use super::file_mutation::{expand_user_path, FileMutation};
use crate::{
    file_edit_ops,
    file_state::session_key,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
pub struct FileWriteArgs {
    pub path: String,
    pub content: String,
    #[serde(default, alias = "expectedRevision")]
    pub expected_revision: Option<String>,
}

pub type FileWriteTool = FileMutation<FileWriteArgs>;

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

        if let Some(warning) = self
            .before_write(ctx, &target, &effective_workspace)
            .await?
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

#[cfg(test)]
#[path = "file_write_tests.rs"]
mod tests;
