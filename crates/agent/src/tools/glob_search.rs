use std::path::PathBuf;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    file_search,
    system_broker::{ClientFsOp, SharedClientFsBroker},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
pub struct GlobSearchArgs {
    /// Server by default. Client searches require an explicit absolute or ~/ desktop path.
    #[serde(default)]
    pub target: super::computer::ComputerTarget,
    /// Glob pattern to match files (e.g., `**/*.rs`, `src/**/*.ts`, `*.{js,jsx}`)
    pub pattern: String,
    /// Directory to search in. Defaults to workspace root. Supports absolute paths.
    pub path: Option<String>,
    /// Maximum number of results to return (default 100)
    #[schemars(range(min = 1))]
    pub limit: Option<u64>,
}

pub struct GlobSearchTool {
    workspace: PathBuf,
    /// A search without a path, or with a relative one, of a bot without a workspace of its
    /// own starts in the `work` folder.
    start_in_work: bool,
    client_fs: Option<SharedClientFsBroker>,
}

impl GlobSearchTool {
    pub fn new(workspace: PathBuf) -> Self {
        Self {
            workspace,
            start_in_work: false,
            client_fs: None,
        }
    }

    pub fn with_client_fs(mut self, broker: SharedClientFsBroker) -> Self {
        self.client_fs = Some(broker);
        self
    }

    /// Starts searches in the workspace's `work` folder when the turn has no workspace of its
    /// own (`rushdino_common::init::WORK_DIR`).
    pub fn starting_in_work(mut self) -> Self {
        self.start_in_work = true;
        self
    }
}

#[async_trait]
impl TypedTool for GlobSearchTool {
    type Args = GlobSearchArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "glob"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("glob", ToolCategory::Registered).with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Find files by glob pattern. Returns matching file paths sorted by modification time \
         (newest first). Supports: `**/*.rs` (recursive), `*.ts` (single dir), \
         `{a,b}` (alternation), `[abc]` (character class)."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let limit = args.limit.unwrap_or(100);
        if args.target == super::computer::ComputerTarget::Client {
            super::computer::ensure_client_fs_allowed(ctx)?;
            let path = super::computer::client_search_path(args.path)?;
            let broker = self.client_fs.as_ref().ok_or_else(|| {
                AppError::Agent(
                    "No desktop client is connected to serve local files. Open the RushDino desktop app to access local paths."
                        .to_owned(),
                )
            })?;
            return broker
                .client_fs_call(ClientFsOp::Glob {
                    pattern: args.pattern,
                    path,
                    limit,
                })
                .await;
        }
        let limit = limit as usize;
        let root = file_search::search_root(
            &self.workspace,
            self.start_in_work,
            ctx.workspace_override.as_deref(),
            args.path.as_deref(),
        )?;
        let hits = file_search::glob_files(&root, &self.workspace, &args.pattern, limit);
        let files: Vec<String> = hits
            .files
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        let mut output = json!({
            "total": hits.total,
            "files": files,
        });
        if hits.total > limit {
            output["truncated"] = json!(true);
            output["showing"] = json!(limit);
        }
        Ok(output)
    }
}

#[cfg(test)]
#[path = "glob_search_tests.rs"]
mod tests;
