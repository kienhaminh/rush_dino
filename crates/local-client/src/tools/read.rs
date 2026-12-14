use std::fmt::Write as _;

use async_trait::async_trait;
use rushdino_client_rpc::RemoteToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    registry::{LocalTool, LocalToolContext},
    tools::snapshot_file,
};

const DEFAULT_LIMIT: u64 = 2000;

#[derive(Deserialize)]
struct Args {
    path: String,
    #[serde(default)]
    offset: u64,
    limit: Option<u64>,
}

pub struct ReadTool;

#[async_trait]
impl LocalTool for ReadTool {
    fn spec(&self) -> RemoteToolSpec {
        RemoteToolSpec {
            name: "read".into(),
            description: "Read a text file directly on the operator's local computer (supports absolute or ~/ paths). Returns a revision token needed by edit and overwriting write.".into(),
            parameters: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "description": "Absolute or ~/ path on the local computer." },
                    "offset": { "type": "integer", "minimum": 0, "description": "0-indexed starting line number (default 0)." },
                    "limit": { "type": "integer", "minimum": 1, "description": "Maximum number of lines to return (default 2000)." }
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
        let limit = parsed.limit.unwrap_or(DEFAULT_LIMIT);
        if limit == 0 {
            return Err("limit must be positive".to_owned());
        }
        let policy = ctx.policy.clone();
        tokio::task::spawn_blocking(move || {
            let path = policy.expand_path(&parsed.path)?;
            policy.check_path_allowed(&path)?;
            let (text, revision) = snapshot_file(&path, policy.max_read_bytes)?;
            let page = paginate(&text, parsed.offset as usize, limit as usize);
            Ok(Value::String(format!("[revision: {revision}]\n{page}")))
        })
        .await
        .map_err(|e| format!("Worker failed: {e}"))?
    }
}

fn paginate(text: &str, offset: usize, limit: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return "[empty file]".to_owned();
    }
    if offset >= total {
        return format!("[file has {total} lines, offset {offset} is past the end]");
    }
    let end = offset.saturating_add(limit).min(total);
    let width = end.to_string().len();
    let mut out = String::new();
    for (index, line) in lines[offset..end].iter().enumerate() {
        let _ = writeln!(out, "{:>width$}\t{line}", offset + index + 1);
    }
    if end < total {
        let _ = write!(
            out,
            "\n[lines {}-{end} of {total} total; continue with offset {end}]",
            offset + 1
        );
    } else if offset > 0 {
        let _ = write!(out, "\n[lines {}-{end} of {total} total]", offset + 1);
    }
    out
}
