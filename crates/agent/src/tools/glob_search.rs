use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde_json::{json, Value};
use walkdir::WalkDir;

use rushdino_common::{AppError, Result};

use rushdino_security::glob::glob_matches;

use crate::{file_edit_ops, tool_registry::Tool, tools::bash::current_tool_execution_context};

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
mod tests {
    use super::*;

    #[test]
    fn glob_syntax_patterns() {
        let cases = [
            ("*.rs", "main.rs", true),
            ("*.rs", "src/main.rs", false),
            ("**/*.rs", "main.rs", true),
            ("**/*.rs", "src/main.rs", true),
            ("**/*.rs", "a/b/c/main.rs", true),
            ("**/*.rs", "main.ts", false),
            ("*.{ts,tsx}", "app.ts", true),
            ("*.{ts,tsx}", "app.tsx", true),
            ("*.{ts,tsx}", "app.js", false),
            ("[abc].txt", "a.txt", true),
            ("[abc].txt", "d.txt", false),
            ("?.txt", "a.txt", true),
            ("?.txt", "ab.txt", false),
            ("src/**/*.ts", "src/app.ts", true),
            ("src/**/*.ts", "src/components/App.ts", true),
            ("src/**/*.ts", "lib/app.ts", false),
        ];

        for (pattern, path, expected) in cases {
            assert_eq!(
                glob_matches(pattern, path),
                expected,
                "pattern {pattern:?}, path {path:?}"
            );
        }
    }

    #[tokio::test]
    async fn finds_files_in_temp_dir() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("main.rs"), "fn main() {}").unwrap();
        std::fs::write(src.join("lib.rs"), "pub mod foo;").unwrap();
        std::fs::write(dir.path().join("readme.md"), "# README").unwrap();

        let tool = GlobSearchTool::new(dir.path().to_path_buf());
        let result = tool.execute(json!({"pattern": "**/*.rs"})).await.unwrap();

        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["total"], 2);
        let files = parsed["files"].as_array().unwrap();
        assert!(files.iter().all(|f| f.as_str().unwrap().ends_with(".rs")));
    }

    #[tokio::test]
    async fn respects_limit() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..10 {
            std::fs::write(dir.path().join(format!("file{i}.txt")), "content").unwrap();
        }

        let tool = GlobSearchTool::new(dir.path().to_path_buf());
        let result = tool
            .execute(json!({"pattern": "*.txt", "limit": 3}))
            .await
            .unwrap();

        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["total"], 10);
        assert_eq!(parsed["showing"], 3);
        assert!(parsed["truncated"].as_bool().unwrap());
        assert_eq!(parsed["files"].as_array().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn skips_credentials_env_and_runtime_db() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("credentials.toml"), "secret").unwrap();
        std::fs::write(dir.path().join(".env.local"), "secret").unwrap();
        std::fs::write(dir.path().join("data.db"), "sqlite").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ok").unwrap();

        let tool = GlobSearchTool::new(dir.path().to_path_buf());
        let result = tool.execute(json!({"pattern": "**/*"})).await.unwrap();
        let parsed: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["total"], 1, "{parsed}");
        let files = parsed["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].as_str().unwrap().ends_with("notes.txt"));
    }
}
