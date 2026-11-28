use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

use async_trait::async_trait;
use regex::Regex;
use serde_json::{json, Value};
use walkdir::WalkDir;

use rushdino_common::{AppError, Result};
use rushdino_security::glob::glob_matches;

use crate::{file_edit_ops, tool_registry::Tool, tools::bash::current_tool_execution_context};

pub struct GrepSearchTool {
    workspace: PathBuf,
}

impl GrepSearchTool {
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
impl Tool for GrepSearchTool {
    fn name(&self) -> &str {
        "grep"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Search file contents using regex patterns. Returns matches with file paths and line numbers. \
         Supports three output modes: `files` (file paths only), `content` (matching lines with context), \
         `count` (match counts per file). Skips binary files and common build directories."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regex pattern to search for in file contents (e.g., `fn\\s+\\w+`, `TODO|FIXME`)"
                },
                "path": {
                    "type": "string",
                    "description": "Directory to search in. Defaults to workspace root."
                },
                "glob": {
                    "type": "string",
                    "description": "File name filter (e.g., `*.rs`, `*.{ts,tsx}`). Only files matching this pattern are searched."
                },
                "outputMode": {
                    "type": "string",
                    "enum": ["files", "content", "count"],
                    "description": "Output format: `files` (default) returns file paths, `content` returns matching lines with context, `count` returns match counts per file."
                },
                "contextLines": {
                    "type": "integer",
                    "description": "Number of lines before and after each match (only for `content` mode, default 0)",
                    "minimum": 0
                },
                "caseInsensitive": {
                    "type": "boolean",
                    "description": "Case-insensitive search (default false)"
                },
                "maxResults": {
                    "type": "integer",
                    "description": "Maximum results to return (default 50)",
                    "minimum": 1
                }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let pattern_str = args
            .get("pattern")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("pattern is required".to_owned()))?;

        let case_insensitive = args
            .get("caseInsensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let regex_pattern = if case_insensitive {
            format!("(?i){pattern_str}")
        } else {
            pattern_str.to_owned()
        };

        let regex = Regex::new(&regex_pattern).map_err(|e| {
            AppError::Validation(format!("invalid regex pattern '{pattern_str}': {e}"))
        })?;

        let output_mode = args
            .get("outputMode")
            .and_then(Value::as_str)
            .unwrap_or("files");

        let context_lines = args
            .get("contextLines")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;

        let max_results = args.get("maxResults").and_then(Value::as_u64).unwrap_or(50) as usize;

        let file_glob = args.get("glob").and_then(Value::as_str);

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
                    "content" => all_matches.extend(file_matches),
                    "count" => file_counts.push((entry.path().to_path_buf(), count)),
                    _ => matching_files.push(entry.path().to_path_buf()),
                }
            }
        }

        let output = match output_mode {
            "content" => {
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
                    "pattern": pattern_str,
                    "mode": "content",
                    "count": results.len(),
                    "results": results,
                })
            }
            "count" => {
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
                    "pattern": pattern_str,
                    "mode": "count",
                    "filesMatched": results.len(),
                    "results": results,
                })
            }
            _ => {
                // "files" mode
                let results: Vec<String> = matching_files
                    .into_iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                json!({
                    "pattern": pattern_str,
                    "mode": "files",
                    "count": results.len(),
                    "files": results,
                })
            }
        };

        serde_json::to_string_pretty(&output)
            .map_err(|e| AppError::Agent(format!("json serialization failed: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Check = fn(&str, &Value);
    type Files = &'static [(&'static str, &'static str)];

    #[tokio::test]
    async fn grep_options_shape_the_matches() {
        const RUST_FILES: &[(&str, &str)] = &[
            ("hello.rs", "fn main() {\n    println!(\"hello\");\n}\n"),
            ("lib.rs", "pub fn greet() {\n    println!(\"greet\");\n}\n"),
            ("notes.txt", "no rust here"),
        ];
        let cases: [(&str, Files, Value, Check); 5] = [
            (
                "files mode with a glob",
                RUST_FILES,
                json!({"pattern": "println!", "glob": "*.rs"}),
                |label, parsed| assert_eq!(parsed["count"], 2, "{label}"),
            ),
            (
                "content mode",
                RUST_FILES,
                json!({"pattern": "fn main", "outputMode": "content"}),
                |label, parsed| {
                    assert_eq!(parsed["count"], 1, "{label}");
                    let first = &parsed["results"][0];
                    assert_eq!(first["line"], 1, "{label}");
                    assert!(
                        first["text"].as_str().unwrap().contains("fn main"),
                        "{label}"
                    );
                },
            ),
            (
                "count mode",
                RUST_FILES,
                json!({"pattern": "println!", "outputMode": "count"}),
                |label, parsed| assert_eq!(parsed["filesMatched"], 2, "{label}"),
            ),
            (
                "case insensitive",
                &[("test.txt", "Hello World\nhello world\n")],
                json!({"pattern": "hello", "caseInsensitive": true, "outputMode": "content"}),
                |label, parsed| assert_eq!(parsed["count"], 2, "{label}"),
            ),
            (
                "context lines",
                &[("code.rs", "line1\nline2\nMATCH\nline4\nline5\n")],
                json!({"pattern": "MATCH", "outputMode": "content", "contextLines": 1}),
                |label, parsed| {
                    let first = &parsed["results"][0];
                    assert_eq!(
                        first["contextBefore"].as_array().unwrap().len(),
                        1,
                        "{label}"
                    );
                    assert_eq!(
                        first["contextAfter"].as_array().unwrap().len(),
                        1,
                        "{label}"
                    );
                },
            ),
        ];
        for (label, files, args, check) in cases {
            let dir = tempfile::tempdir().unwrap();
            for (name, content) in files {
                fs::write(dir.path().join(name), content).unwrap();
            }
            let tool = GrepSearchTool::new(dir.path().to_path_buf());
            let result = tool.execute(args).await.unwrap();
            let parsed: Value = serde_json::from_str(&result).unwrap();
            check(label, &parsed);
        }
    }

    #[tokio::test]
    async fn skips_credentials_env_and_runtime_db() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("credentials.toml"), "TOKEN_SECRET=123").unwrap();
        fs::write(dir.path().join(".env"), "TOKEN_SECRET=456").unwrap();
        fs::write(dir.path().join("data.db"), "TOKEN_SECRET=789").unwrap();
        fs::write(dir.path().join("notes.txt"), "TOKEN_SECRET=visible").unwrap();

        let tool = GrepSearchTool::new(dir.path().to_path_buf());
        let result = tool
            .execute(json!({"pattern": "TOKEN_SECRET", "outputMode": "content"}))
            .await
            .unwrap();
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["count"], 1, "{parsed}");
        assert!(parsed["results"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("notes.txt"));
    }
}
