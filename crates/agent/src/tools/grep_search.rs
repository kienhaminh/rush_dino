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

#[derive(Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GrepOutputMode {
    #[default]
    Files,
    Content,
    Count,
}

#[derive(Deserialize, JsonSchema)]
pub struct GrepSearchArgs {
    /// Server by default. Client searches require an explicit absolute or ~/ desktop path.
    #[serde(default)]
    pub target: super::computer::ComputerTarget,
    /// Regex pattern to search for in file contents (e.g., `fn\\s+\\w+`, `TODO|FIXME`)
    pub pattern: String,
    /// Directory to search in. Defaults to workspace root.
    pub path: Option<String>,
    /// File name filter (e.g., `*.rs`, `*.{ts,tsx}`). Only files matching this pattern are searched.
    pub glob: Option<String>,
    /// Output format: `files` (default) returns file paths, `content` returns matching lines with context, `count` returns match counts per file.
    #[serde(alias = "outputMode")]
    pub output_mode: Option<GrepOutputMode>,
    /// Number of lines before and after each match (only for `content` mode, default 0)
    #[serde(alias = "contextLines")]
    pub context_lines: Option<u64>,
    /// Case-insensitive search (default false)
    #[serde(alias = "caseInsensitive")]
    pub case_insensitive: Option<bool>,
    /// Maximum results to return (default 50)
    #[serde(alias = "maxResults")]
    #[schemars(range(min = 1))]
    pub max_results: Option<u64>,
}

pub struct GrepSearchTool {
    workspace: PathBuf,
    /// A search without a path, or with a relative one, of a bot without a workspace of its
    /// own starts in the `work` folder.
    start_in_work: bool,
    client_fs: Option<SharedClientFsBroker>,
}

impl GrepSearchTool {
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
impl TypedTool for GrepSearchTool {
    type Args = GrepSearchArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "grep"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("grep", ToolCategory::Registered).with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Search file contents using regex patterns. Returns matches with file paths and line numbers. \
         Supports three output modes: `files` (file paths only), `content` (matching lines with context), \
         `count` (match counts per file). Skips binary files and common build directories."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let output_mode = args.output_mode.unwrap_or_default();
        if args.target == super::computer::ComputerTarget::Client {
            super::computer::ensure_client_fs_allowed(ctx)?;
            let path = super::computer::client_search_path(args.path)?;
            let broker = self.client_fs.as_ref().ok_or_else(|| {
                AppError::Agent(
                    "No desktop client is connected to serve local files. Open the RushDino desktop app to access local paths."
                        .to_owned(),
                )
            })?;
            let mode = match output_mode {
                GrepOutputMode::Files => "files",
                GrepOutputMode::Content => "content",
                GrepOutputMode::Count => "count",
            };
            return broker
                .client_fs_call(ClientFsOp::Grep {
                    pattern: args.pattern,
                    path,
                    glob: args.glob,
                    output_mode: mode.to_owned(),
                    context_lines: args.context_lines.unwrap_or(0),
                    case_insensitive: args.case_insensitive.unwrap_or(false),
                    max_results: args.max_results.unwrap_or(50),
                })
                .await;
        }
        let root = file_search::search_root(
            &self.workspace,
            self.start_in_work,
            ctx.workspace_override.as_deref(),
            args.path.as_deref(),
        )?;
        let query = file_search::GrepQuery {
            pattern: &args.pattern,
            case_insensitive: args.case_insensitive.unwrap_or(false),
            file_glob: args.glob.as_deref(),
            context_lines: args.context_lines.unwrap_or(0) as usize,
            max_matches: args.max_results.unwrap_or(50) as usize,
        };
        let all_matches = file_search::grep_files(&root, &self.workspace, &query)?;
        let mut file_counts: Vec<(PathBuf, usize)> = Vec::new();
        for m in &all_matches {
            match file_counts.last_mut() {
                Some((path, count)) if *path == m.path => *count += 1,
                _ => file_counts.push((m.path.clone(), 1)),
            }
        }

        Ok(match output_mode {
            GrepOutputMode::Content => {
                let results: Vec<Value> = all_matches
                    .into_iter()
                    .map(|m| {
                        let mut obj = json!({
                            "path": m.path.to_string_lossy(),
                            "line": m.line_number,
                            "text": m.text,
                        });
                        if !m.context_before.is_empty() {
                            obj["context_before"] = json!(m.context_before);
                        }
                        if !m.context_after.is_empty() {
                            obj["context_after"] = json!(m.context_after);
                        }
                        obj
                    })
                    .collect();
                json!({
                    "pattern": args.pattern,
                    "mode": "content",
                    "count": results.len(),
                    "results": results,
                })
            }
            GrepOutputMode::Count => {
                let results: Vec<Value> = file_counts
                    .into_iter()
                    .map(|(path, count)| {
                        json!({
                            "path": path.to_string_lossy(),
                            "count": count,
                        })
                    })
                    .collect();
                json!({
                    "pattern": args.pattern,
                    "mode": "count",
                    "files_matched": results.len(),
                    "results": results,
                })
            }
            GrepOutputMode::Files => {
                let results: Vec<String> = file_counts
                    .into_iter()
                    .map(|(p, _)| p.to_string_lossy().to_string())
                    .collect();
                json!({
                    "pattern": args.pattern,
                    "mode": "files",
                    "count": results.len(),
                    "files": results,
                })
            }
        })
    }
}

#[cfg(test)]
#[path = "grep_search_tests.rs"]
mod tests;
