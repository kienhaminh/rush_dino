use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

use async_trait::async_trait;
use regex::Regex;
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

#[derive(Default, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GrepOutputMode {
    #[default]
    Files,
    Content,
    Count,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GrepSearchArgs {
    /// Regex pattern to search for in file contents (e.g., `fn\\s+\\w+`, `TODO|FIXME`)
    pub pattern: String,
    /// Directory to search in. Defaults to workspace root.
    pub path: Option<String>,
    /// File name filter (e.g., `*.rs`, `*.{ts,tsx}`). Only files matching this pattern are searched.
    pub glob: Option<String>,
    /// Output format: `files` (default) returns file paths, `content` returns matching lines with context, `count` returns match counts per file.
    pub output_mode: Option<GrepOutputMode>,
    /// Number of lines before and after each match (only for `content` mode, default 0)
    pub context_lines: Option<u64>,
    /// Case-insensitive search (default false)
    pub case_insensitive: Option<bool>,
    /// Maximum results to return (default 50)
    #[schemars(range(min = 1))]
    pub max_results: Option<u64>,
}

pub struct GrepSearchTool {
    workspace: PathBuf,
    /// A search without a path, or with a relative one, of a bot without a workspace of its
    /// own starts in the `work` folder.
    start_in_work: bool,
}

impl GrepSearchTool {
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

#[derive(Debug)]
struct GrepMatch {
    path: PathBuf,
    line_number: usize,
    text: String,
    context_before: Vec<String>,
    context_after: Vec<String>,
}

fn search_file(
    path: &Path,
    regex: &Regex,
    context_lines: usize,
    max_matches: usize,
) -> Vec<GrepMatch> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };

    let reader = BufReader::new(file);
    let lines: Vec<String> = reader.lines().map_while(std::result::Result::ok).collect();
    let mut matches = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        if matches.len() >= max_matches {
            break;
        }
        if regex.is_match(line) {
            let start = i.saturating_sub(context_lines);
            let end = (i + context_lines + 1).min(lines.len());

            let context_before = lines[start..i].to_vec();
            let context_after = if i + 1 < end {
                lines[i + 1..end].to_vec()
            } else {
                Vec::new()
            };

            matches.push(GrepMatch {
                path: path.to_path_buf(),
                line_number: i + 1, // 1-indexed
                text: line.clone(),
                context_before,
                context_after,
            });
        }
    }

    matches
}

#[async_trait]
impl TypedTool for GrepSearchTool {
    type Args = GrepSearchArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "grep"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(
            "grep",
            ToolCategory::Registered,
            ToolAvailability::FullWorkspace,
        )
        .with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Search file contents using regex patterns. Returns matches with file paths and line numbers. \
         Supports three output modes: `files` (file paths only), `content` (matching lines with context), \
         `count` (match counts per file). Skips binary files and common build directories."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let regex_pattern = if args.case_insensitive.unwrap_or(false) {
            format!("(?i){}", args.pattern)
        } else {
            args.pattern.clone()
        };

        let regex = Regex::new(&regex_pattern).map_err(|e| {
            AppError::Validation(format!("invalid regex pattern '{}': {e}", args.pattern))
        })?;

        let output_mode = args.output_mode.unwrap_or_default();
        let context_lines = args.context_lines.unwrap_or(0) as usize;
        let max_results = args.max_results.unwrap_or(50) as usize;
        let file_glob = args.glob.as_deref();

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

        // Collect matching files.
        let mut all_matches: Vec<GrepMatch> = Vec::new();
        let mut file_counts: Vec<(PathBuf, usize)> = Vec::new();
        let mut matching_files: Vec<PathBuf> = Vec::new();
        let mut total_collected = 0usize;

        for entry in WalkDir::new(&search_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| e.file_name().to_str().is_none_or(|name| !should_skip(name)))
        {
            if total_collected >= max_results {
                break;
            }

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

            // Apply file glob filter.
            if let Some(glob_pattern) = file_glob {
                let filename = entry.file_name().to_string_lossy();
                if !glob_matches(glob_pattern, &filename) {
                    continue;
                }
            }

            // Skip binary files (check first 512 bytes for null bytes).
            if let Ok(data) = fs::read(entry.path()) {
                let check_len = data.len().min(512);
                if data[..check_len].contains(&0) {
                    continue;
                }
            }

            let remaining = max_results.saturating_sub(total_collected);
            let file_matches = search_file(entry.path(), &regex, context_lines, remaining);

            if !file_matches.is_empty() {
                let count = file_matches.len();
                total_collected += count;

                match output_mode {
                    GrepOutputMode::Content => all_matches.extend(file_matches),
                    GrepOutputMode::Count => file_counts.push((entry.path().to_path_buf(), count)),
                    GrepOutputMode::Files => matching_files.push(entry.path().to_path_buf()),
                }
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
                            obj["contextBefore"] = json!(m.context_before);
                        }
                        if !m.context_after.is_empty() {
                            obj["contextAfter"] = json!(m.context_after);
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
                    "filesMatched": results.len(),
                    "results": results,
                })
            }
            GrepOutputMode::Files => {
                let results: Vec<String> = matching_files
                    .into_iter()
                    .map(|p| p.to_string_lossy().to_string())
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
