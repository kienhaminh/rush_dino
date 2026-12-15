use async_trait::async_trait;
use rushdino_client_rpc::RemoteToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    registry::{LocalTool, LocalToolContext},
    tools::save_checked,
};

#[derive(Deserialize)]
struct Args {
    path: String,
    content: String,
    #[serde(default, alias = "expectedRevision")]
    expected_revision: Option<String>,
}

pub struct WriteTool;

#[async_trait]
impl LocalTool for WriteTool {
    fn spec(&self) -> RemoteToolSpec {
        RemoteToolSpec {
            name: "write".into(),
            description: "Create or overwrite a file on the operator's local computer (supports absolute or ~/ paths). Overwriting an existing file requires expected_revision from read.".into(),
            parameters: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["path", "content"],
                "properties": {
                    "path": { "type": "string", "description": "Absolute or ~/ path on the local computer." },
                    "content": { "type": "string", "description": "Full UTF-8 text content to write." },
                    "expected_revision": { "type": ["string", "null"], "description": "Revision token from read when overwriting an existing file." }
                }
            }),
            category: Some("files".into()),
            concurrency_safe: false,
            timeout_secs: Some(30),
        }
    }

    async fn execute(&self, ctx: &LocalToolContext, args: Value) -> Result<Value, String> {
        let parsed: Args =
            serde_json::from_value(args).map_err(|e| format!("Invalid arguments: {e}"))?;
        let policy = ctx.policy.clone();
        tokio::task::spawn_blocking(move || {
            if parsed.content.len() > policy.max_write_bytes {
                return Err("Content exceeds write limit".to_owned());
            }
            let path = policy.expand_path(&parsed.path)?;
            policy.check_path_allowed(&path)?;
            save_checked(
                &path,
                &parsed.content,
                parsed.expected_revision.as_deref(),
                policy.max_read_bytes,
            )?;
            let lines = parsed.content.lines().count();
            let msg = if parsed.expected_revision.is_some() {
                format!(
                    "Wrote {} ({lines} lines, {} bytes).",
                    path.display(),
                    parsed.content.len()
                )
            } else {
                format!(
                    "Created {} ({lines} lines, {} bytes).",
                    path.display(),
                    parsed.content.len()
                )
            };
            Ok(Value::String(msg))
        })
        .await
        .map_err(|e| format!("Worker failed: {e}"))?
    }
}
