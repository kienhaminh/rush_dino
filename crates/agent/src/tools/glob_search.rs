use std::path::PathBuf;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::{
    file_search,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
pub struct GlobSearchArgs {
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
}

impl GlobSearchTool {
    pub fn new(workspace: PathBuf) -> Self {
        Self {
            workspace,
            start_in_work: false,
        }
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

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::GLOB;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered).with_concurrency_safe(true)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let limit = args.limit.unwrap_or(100) as usize;
        let root = file_search::search_root_fenced(
            &self.workspace,
            self.start_in_work,
            ctx.workspace_override.as_deref(),
            ctx.is_workspace_fenced(),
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
