use std::{fs, path::PathBuf};

use async_trait::async_trait;
use globset::GlobBuilder;
use regex::RegexBuilder;
use rushdino_client_rpc::RemoteToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::{
    registry::{LocalTool, LocalToolContext},
    tools::resolve_search_root,
};

local_args! {
    #[derive(Deserialize)]
    struct Args {
        required {
            pattern: String => { "type": "string", "description": "Regular expression pattern." },
            path: String => {
                "type": "string",
                "description": "Explicit absolute or ~/ directory or file to search."
            },
        }
        optional {
            glob: Option<String> => {
                "type": ["string", "null"],
                "description": "Optional filename glob filter."
            },
            output_mode: Option<String> => {
                "type": "string",
                "enum": ["files", "content", "count"],
                "description": "Output mode (default 'files')."
            },
            context_lines: Option<u64> => {
                "type": "integer",
                "minimum": 0,
                "description": "Lines of context around matches in 'content' mode."
            },
            #[serde(default)]
            case_insensitive: bool => { "type": "boolean" },
            max_results: Option<u64> => {
                "type": "integer",
                "minimum": 1,
                "description": "Maximum matches (default 100)."
            },
        }
    }
}

pub struct GrepTool;

#[async_trait]
impl LocalTool for GrepTool {
    fn spec(&self) -> RemoteToolSpec {
        RemoteToolSpec {
            name: "grep".into(),
            description: "Search file contents with a regular expression inside an explicit local directory or file (absolute or ~/ path).".into(),
            parameters: Args::parameters(),
            category: Some("files".into()),
            concurrency_safe: true,
            timeout_secs: Some(30),
        }
    }

    async fn execute(&self, ctx: &LocalToolContext, args: Value) -> Result<Value, String> {
        let parsed: Args =
            serde_json::from_value(args).map_err(|e| format!("Invalid arguments: {e}"))?;
        let output_mode = parsed.output_mode.unwrap_or_else(|| "files".into());
        let context_lines = parsed.context_lines.unwrap_or(0) as usize;
        let max_results = parsed.max_results.unwrap_or(100).max(1) as usize;
        let policy = ctx.policy.clone();
        let cancel = ctx.cancel.clone();

        tokio::task::spawn_blocking(move || {
            let root = resolve_search_root(&policy, &parsed.path)?;
            let regex = RegexBuilder::new(&parsed.pattern)
                .case_insensitive(parsed.case_insensitive)
                .build()
                .map_err(|e| format!("Invalid regex pattern: {e}"))?;
            let glob_matcher = match parsed.glob.as_deref() {
                Some(g) => Some(
                    GlobBuilder::new(g)
                        .literal_separator(false)
                        .build()
                        .map_err(|e| format!("Invalid file glob: {e}"))?
                        .compile_matcher(),
                ),
                None => None,
            };

            let mut content_results: Vec<Value> = Vec::new();
            let mut file_counts: Vec<(PathBuf, usize)> = Vec::new();
            let mut total_matches = 0usize;

            let walker = WalkDir::new(&root).follow_links(false).into_iter();
            'walk: for entry in walker.filter_entry(|e| {
                if e.depth() > 0
                    && e.file_type().is_dir()
                    && policy.should_skip_search_dir(e.path())
                {
                    return false;
                }
                !policy.is_sensitive_path(e.path())
            }) {
                if cancel.is_cancelled() {
                    return Err("Tool invocation cancelled".to_owned());
                }
                let Ok(entry) = entry else { continue };
                if !entry.file_type().is_file() {
                    continue;
                }
                if let Some(matcher) = &glob_matcher {
                    let name_match = entry
                        .path()
                        .file_name()
                        .is_some_and(|n| matcher.is_match(n));
                    let rel_match = entry
                        .path()
                        .strip_prefix(&root)
                        .is_ok_and(|rel| matcher.is_match(rel));
                    if !name_match && !rel_match {
                        continue;
                    }
                }
                let Ok(meta) = entry.metadata() else { continue };
                if meta.len() > policy.max_grep_file_bytes {
                    continue;
                }
                let Ok(bytes) = fs::read(entry.path()) else {
                    continue;
                };
                if bytes.contains(&0) {
                    continue;
                }
                let Ok(text) = std::str::from_utf8(&bytes) else {
                    continue;
                };

                let lines: Vec<&str> = text.lines().collect();
                let mut count_in_file = 0usize;
                for (idx, line) in lines.iter().enumerate() {
                    if regex.is_match(line) {
                        count_in_file += 1;
                        total_matches += 1;
                        if output_mode == "content" {
                            let mut obj = json!({
                                "path": entry.path().to_string_lossy(),
                                "line": idx + 1,
                                "text": line,
                            });
                            if context_lines > 0 {
                                let start = idx.saturating_sub(context_lines);
                                let end = (idx + 1 + context_lines).min(lines.len());
                                if start < idx {
                                    obj["context_before"] = json!(&lines[start..idx]);
                                }
                                if idx + 1 < end {
                                    obj["context_after"] = json!(&lines[idx + 1..end]);
                                }
                            }
                            content_results.push(obj);
                        }
                        if total_matches >= max_results {
                            if count_in_file > 0 {
                                file_counts.push((entry.path().to_path_buf(), count_in_file));
                            }
                            break 'walk;
                        }
                    }
                }
                if count_in_file > 0 {
                    file_counts.push((entry.path().to_path_buf(), count_in_file));
                }
            }

            Ok(match output_mode.as_str() {
                "content" => json!({
                    "pattern": parsed.pattern,
                    "mode": "content",
                    "count": content_results.len(),
                    "results": content_results,
                }),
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
                        "pattern": parsed.pattern,
                        "mode": "count",
                        "files_matched": results.len(),
                        "results": results,
                    })
                }
                _ => {
                    let files: Vec<String> = file_counts
                        .into_iter()
                        .map(|(p, _)| p.to_string_lossy().to_string())
                        .collect();
                    json!({
                        "pattern": parsed.pattern,
                        "mode": "files",
                        "count": files.len(),
                        "files": files,
                    })
                }
            })
        })
        .await
        .map_err(|e| format!("Worker failed: {e}"))?
    }
}
