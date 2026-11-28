use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde_json::{json, Value};
use walkdir::WalkDir;

use rushdino_common::{AppError, Result};

use rushdino_security::glob::glob_matches;

use crate::{file_edit_ops, tool_registry::Tool, runtime_context::current_tool_execution_context};

pub struct GlobSearchTool {
    workspace: PathBuf,
}

impl GlobSearchTool {
    pub fn new(workspace: PathBuf) -> Self {
        Self { workspace }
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
impl Tool for GlobSearchTool {
    fn name(&self) -> &str {
        "glob"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Find files by glob pattern. Returns matching file paths sorted by modification time \
         (newest first). Supports: `**/*.rs` (recursive), `*.ts` (single dir), \
         `{a,b}` (alternation), `[abc]` (character class)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Glob pattern to match files (e.g., `**/*.rs`, `src/**/*.ts`, `*.{js,jsx}`)"
                },
                "path": {
                    "type": "string",
                    "description": "Directory to search in. Defaults to workspace root. Supports absolute paths."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of results to return (default 100)",
                    "minimum": 1
                }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let pattern = args
            .get("pattern")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("pattern is required".to_owned()))?;

        let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;

        let effective_workspace = current_tool_execution_context()
            .and_then(|ctx| ctx.workspace_override)
            .unwrap_or_else(|| self.workspace.clone());

        let search_root = match args.get("path").and_then(Value::as_str) {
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
            if glob_matches(pattern, &rel_str) {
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

        serde_json::to_string_pretty(&output)
            .map_err(|e| AppError::Agent(format!("json serialization failed: {e}")))
    }
}

#[cfg(test)]
#[path = "glob_search_tests.rs"]
mod tests;
