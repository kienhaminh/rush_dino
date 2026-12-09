use std::path::{Path, PathBuf};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use walkdir::WalkDir;

use rushdino_common::{AppError, Result};

use rushdino_security::glob::glob_matches;

use crate::{
    file_edit_ops,
    tool_contract::{ToolAvailability, ToolCategory, ToolContext, ToolMetadata, TypedTool},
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

/// Check if path should be ignored (common VCS and build directories).
fn should_skip(name: &str) -> bool {
    matches!(
        name,
        ".git" | ".locks" | "node_modules" | "target" | ".next" | "dist" | "__pycache__" | ".venv"
    )
}

#[async_trait]
impl TypedTool for GlobSearchTool {
    type Args = GlobSearchArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "glob"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(
            "glob",
            ToolCategory::Registered,
            ToolAvailability::FullWorkspace,
        )
        .with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Find files by glob pattern. Returns matching file paths sorted by modification time \
         (newest first). Supports: `**/*.rs` (recursive), `*.ts` (single dir), \
         `{a,b}` (alternation), `[abc]` (character class)."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let limit = args.limit.unwrap_or(100) as usize;

        let effective_workspace = ctx.workspace_override.clone().unwrap_or_else(|| {
            if self.start_in_work {
                rushdino_common::init::work_dir(&self.workspace)
            } else {
                self.workspace.clone()
            }
        });

        let search_root = match args.path.as_deref() {
            Some(p) if Path::new(p).is_absolute() => PathBuf::from(p),
            Some(p) => effective_workspace.join(p),
            None => effective_workspace,
        };

        if !search_root.is_dir() {
            return Err(AppError::Validation(format!(
                "search path '{}' is not a directory",
                search_root.display()
            )));
        }

        // Walk directory tree, filtering by glob pattern.
        let mut matches: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();

        for entry in WalkDir::new(&search_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| e.file_name().to_str().is_none_or(|name| !should_skip(name)))
        {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };

            if !entry.file_type().is_file() {
                continue;
            }
            if file_edit_ops::is_read_denied(entry.path(), &self.workspace) {
                continue;
            }

            let rel_path = match entry.path().strip_prefix(&search_root) {
                Ok(rel) => rel,
                Err(_) => continue,
            };

            let rel_str = rel_path.to_string_lossy();
            if glob_matches(&args.pattern, &rel_str) {
                let mtime = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(std::time::UNIX_EPOCH);
                matches.push((entry.path().to_path_buf(), mtime));
            }
        }

        // Sort by modification time descending (newest first).
        matches.sort_by_key(|entry| std::cmp::Reverse(entry.1));

        let total = matches.len();
        let truncated = total > limit;
        let results: Vec<String> = matches
            .into_iter()
            .take(limit)
            .map(|(p, _)| p.to_string_lossy().to_string())
            .collect();

        let mut output = json!({
            "total": total,
            "files": results,
        });

        if truncated {
            output["truncated"] = json!(true);
            output["showing"] = json!(limit);
        }

        Ok(output)
    }
}

#[cfg(test)]
#[path = "glob_search_tests.rs"]
mod tests;
