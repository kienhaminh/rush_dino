use std::{cmp::Reverse, path::PathBuf, time::SystemTime};

use async_trait::async_trait;
use globset::GlobBuilder;
use rushdino_client_rpc::RemoteToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::{
    registry::{LocalTool, LocalToolContext},
    tools::resolve_search_root,
};

#[derive(Deserialize)]
struct Args {
    pattern: String,
    path: String,
    limit: Option<u64>,
}

pub struct GlobTool;

#[async_trait]
impl LocalTool for GlobTool {
    fn spec(&self) -> RemoteToolSpec {
        RemoteToolSpec {
            name: "glob".into(),
            description: "Find files matching a glob pattern inside an explicit local directory (absolute or ~/ path).".into(),
            parameters: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["pattern", "path"],
                "properties": {
                    "pattern": { "type": "string", "description": "Glob pattern such as '**/*.rs'." },
                    "path": { "type": "string", "description": "Explicit absolute or ~/ directory to search." },
                    "limit": { "type": "integer", "minimum": 1, "description": "Maximum number of files to return (default 200)." }
                }
            }),
            category: Some("files".into()),
            concurrency_safe: true,
            timeout_secs: Some(30),
        }
    }

    async fn execute(&self, ctx: &LocalToolContext, args: Value) -> Result<Value, String> {
        let parsed: Args =
            serde_json::from_value(args).map_err(|e| format!("Invalid arguments: {e}"))?;
        let limit = parsed.limit.unwrap_or(200);
        let policy = ctx.policy.clone();
        let cancel = ctx.cancel.clone();
        tokio::task::spawn_blocking(move || {
            let root = resolve_search_root(&policy, &parsed.path)?;
            let matcher = GlobBuilder::new(&parsed.pattern)
                .literal_separator(false)
                .build()
                .map_err(|e| format!("Invalid glob pattern: {e}"))?
                .compile_matcher();

            let mut matched: Vec<(SystemTime, PathBuf)> = Vec::new();
            let walker = WalkDir::new(&root).follow_links(false).into_iter();
            for entry in walker.filter_entry(|e| {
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
                let rel = entry.path().strip_prefix(&root).unwrap_or(entry.path());
                if matcher.is_match(rel) || matcher.is_match(entry.path()) {
                    let mtime = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    matched.push((mtime, entry.into_path()));
                }
            }

            matched.sort_by_key(|(mtime, _)| Reverse(*mtime));
            let total = matched.len();
            let limit = (limit as usize).max(1);
            let files: Vec<String> = matched
                .into_iter()
                .take(limit)
                .map(|(_, p)| p.to_string_lossy().to_string())
                .collect();

            let mut out = json!({
                "total": total,
                "files": files,
            });
            if total > limit {
                out["truncated"] = json!(true);
                out["showing"] = json!(limit);
            }
            Ok(out)
        })
        .await
        .map_err(|e| format!("Worker failed: {e}"))?
    }
}
