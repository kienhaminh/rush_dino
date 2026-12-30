use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;

use crate::{
    file_edit_ops,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

/// Default maximum number of lines returned per read.
const DEFAULT_LIMIT: u64 = 2000;

#[derive(Default, Deserialize, JsonSchema)]
pub struct FileReadArgs {
    pub path: String,
    pub offset: Option<u64>,
    #[schemars(range(min = 1))]
    pub limit: Option<u64>,
    pub length: Option<usize>,
    #[schemars(range(min = 1))]
    pub page: Option<u32>,
    pub frame_sec: Option<f64>,
    #[schemars(length(min = 1, max = 12))]
    pub frame_times: Option<Vec<f64>>,
    pub raw: Option<bool>,
}

pub struct FileReadTool {
    reads: Option<Arc<dyn crate::tool_registry::ConversationReads>>,
    /// Home directory (~/.rushdino). Relative paths are resolved here so that
    /// sub-paths like `memory/daily/YYYY-MM-DD.md` or `documents/foo.txt` work
    /// without requiring the caller to supply an absolute path.
    home_dir: PathBuf,
}

impl FileReadTool {
    pub fn new(home_dir: PathBuf) -> Self {
        Self {
            home_dir,
            reads: None,
        }
    }

    pub fn with_reads(
        mut self,
        reads: Option<Arc<dyn crate::tool_registry::ConversationReads>>,
    ) -> Self {
        self.reads = reads;
        self
    }
}

/// Resolve relative paths against the workspace or its default work folder first.
/// Fall back to the runtime home for memory and document paths.
fn read_root(ctx: &ToolContext, home: &Path, relative: &str) -> PathBuf {
    let start = ctx
        .workspace_override
        .clone()
        .unwrap_or_else(|| home.join(rushdino_common::init::WORK_DIR));
    if ctx.is_workspace_fenced() || start.join(relative).exists() {
        start
    } else {
        home.to_path_buf()
    }
}

/// Resolve files for server-side visual tools without exposing protected
/// runtime state. A Space mission stays inside the project it was given.
pub fn visual_input_path(ctx: &ToolContext, home: &Path, input: &str) -> Result<PathBuf> {
    let path = Path::new(input);
    let root = read_root(ctx, home, input);
    let target = root.join(path);
    let resolved = if ctx.is_workspace_fenced() || path.is_relative() {
        let allowed = if ctx.is_workspace_fenced() {
            ctx.pinned_folder()
                .ok_or_else(|| AppError::Validation("Missing workspace".into()))?
                .to_path_buf()
        } else {
            root.clone()
        };
        validate_path(&target, std::slice::from_ref(&allowed))
            .map_err(|e| AppError::Validation(format!("Invalid visual input: {e}")))?
    } else {
        target.canonicalize()?
    };
    if !resolved.is_file()
        || file_edit_ops::is_read_denied(&target, home)
        || file_edit_ops::is_read_denied(&resolved, home)
    {
        return Err(AppError::Validation(
            "Expected a readable project file".into(),
        ));
    }
    Ok(resolved)
}

#[async_trait]
impl TypedTool for FileReadTool {
    type Args = FileReadArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::READ;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Files).with_concurrency_safe(true)
    }

    fn action_scope(&self, args: &serde_json::Value) -> crate::ActionScope {
        if args["path"]
            .as_str()
            .is_some_and(|p| p.starts_with("rushdino://source/"))
        {
            crate::ActionScope::Conversation
        } else {
            crate::ActionScope::Workspace
        }
    }

    fn returns_outside_content(&self, args: &serde_json::Value) -> bool {
        args["path"]
            .as_str()
            .is_some_and(|p| p.starts_with("rushdino://"))
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if args.path.starts_with("rushdino://") {
            return self
                .reads
                .as_ref()
                .ok_or_else(|| AppError::Validation("Conversation reads are unavailable".into()))?
                .read(ctx, args)
                .await;
        }
        let offset = args.offset.unwrap_or(0);
        let limit = args.limit.unwrap_or(DEFAULT_LIMIT);
        let (offset, limit) = (offset as usize, limit as usize);
        let path = Path::new(&args.path);

        if ctx.is_workspace_fenced() {
            let workspace = ctx
                .pinned_folder()
                .ok_or_else(|| AppError::Validation("Missing pinned Space workspace".into()))?
                .to_path_buf();
            let target = if path.is_absolute() {
                path.to_path_buf()
            } else {
                workspace.join(path)
            };
            let canonical = validate_path(&target, std::slice::from_ref(&workspace)).map_err(
                |e| {
                    if path.is_relative()
                        && path.components().all(|part| {
                            matches!(
                                part,
                                std::path::Component::Normal(_) | std::path::Component::CurDir
                            )
                        })
                        && matches!(
                            target.symlink_metadata(),
                            Err(err) if err.kind() == std::io::ErrorKind::NotFound
                        )
                    {
                        return AppError::Validation(format!(
                            "File not found: {}. Check the path and list the parent directory before retrying.",
                            args.path
                        ));
                    }
                    AppError::Validation(format!("Path is outside the pinned Space: {e}"))
                },
            )?;
            if file_edit_ops::is_read_denied(&target, &self.home_dir)
                || file_edit_ops::is_read_denied(&canonical, &self.home_dir)
            {
                return Err(AppError::Validation(
                    "Access denied: this file contains private credentials or protected runtime state. \
                     Credentials are entered in Settings → API Keys."
                        .to_owned(),
                ));
            }
            return file_edit_ops::read_file(&canonical, offset, limit).await;
        }

        // INTENTIONAL: Absolute paths bypass all root validation by design.
        // The agent is trusted — the operator controls which agents run and what
        // they can access. This is not exposed to untrusted external input.
        if path.is_absolute() {
            if file_edit_ops::is_read_denied(path, &self.home_dir) {
                return Err(AppError::Validation(
                    "Access denied: this file contains private credentials or protected runtime state. \
                     Credentials are entered in Settings → API Keys."
                        .to_owned(),
                ));
            }
            let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            file_edit_ops::read_file(&resolved, offset, limit).await
        } else {
            let root = read_root(ctx, &self.home_dir, &args.path);
            let target = root.join(&args.path);
            let canonical = validate_path(&target, std::slice::from_ref(&root))
                .map_err(|e| {
                    if path.components().all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir))
                        && matches!(target.symlink_metadata(), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
                    {
                        return AppError::Validation(format!(
                            "File not found: {}. Check the path and list the parent directory before retrying.",
                            args.path
                        ));
                    }
                    AppError::Validation(format!("invalid path: {e}"))
                })?;
            if file_edit_ops::is_read_denied(&canonical, &self.home_dir) {
                return Err(AppError::Validation(
                    "Access denied: this file contains private credentials or protected runtime state. \
                     Credentials are entered in Settings → API Keys."
                        .to_owned(),
                ));
            }
            file_edit_ops::read_file(&canonical, offset, limit).await
        }
    }
}

#[cfg(test)]
#[path = "file_read_tests.rs"]
mod tests;

#[cfg(test)]
mod fenced_tests {
    use super::*;
    use crate::tool_contract::TypedTool;

    #[tokio::test]
    async fn fenced_read_forbids_escaping_workspace_and_home_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let space = dir.path().join("space");
        let outside = dir.path().join("outside.txt");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&space).unwrap();
        std::fs::write(home.join("home_secret.txt"), "home").unwrap();
        std::fs::write(&outside, "outside").unwrap();
        std::fs::write(space.join("inside.txt"), "inside").unwrap();

        let tool = FileReadTool::new(home);
        let ctx = ToolContext {
            workspace_override: Some(space.canonicalize().unwrap()),
            space_binding: crate::space_binding::SpaceBinding::legacy_pinned(
                "m1",
                space.canonicalize().unwrap(),
            ),
            ..Default::default()
        };
        let ok = tool
            .call(
                &ctx,
                FileReadArgs {
                    path: "inside.txt".into(),
                    offset: None,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(ok.contains("inside"));

        for escaping in [
            "home_secret.txt".to_owned(),
            "../outside.txt".to_owned(),
            outside.to_string_lossy().into_owned(),
        ] {
            let err = tool
                .call(
                    &ctx,
                    FileReadArgs {
                        path: escaping.clone(),
                        offset: None,
                        ..Default::default()
                    },
                )
                .await
                .expect_err(&escaping);
            assert!(
                err.to_string().contains("outside the pinned Space")
                    || err.to_string().contains("File not found"),
                "{escaping}: {err}"
            );
        }
    }
}
