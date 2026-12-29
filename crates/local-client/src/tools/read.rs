use async_trait::async_trait;
use rushdino_client_rpc::{file_page, RemoteToolSpec};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    registry::{LocalTool, LocalToolContext},
    tools::snapshot_file,
};

const DEFAULT_LIMIT: u64 = 2000;

local_args! {
    #[derive(Deserialize)]
    struct Args {
        required {
            path: String => { "type": "string", "description": "Absolute or ~/ path on the local computer." },
        }
        optional {
            #[serde(default)]
            offset: u64 => {
                "type": "integer",
                "minimum": 0,
                "description": "0-indexed starting line number (default 0)."
            },
            limit: Option<u64> => {
                "type": "integer",
                "minimum": 1,
                "description": "Maximum number of lines to return (default 2000)."
            },
        }
    }
}

pub struct ReadTool;

#[async_trait]
impl LocalTool for ReadTool {
    fn spec(&self) -> RemoteToolSpec {
        RemoteToolSpec {
            name: "read".into(),
            description: "Read a text file directly on the operator's local computer (supports absolute or ~/ paths). Returns a revision token needed by edit and overwriting write.".into(),
            parameters: Args::parameters(),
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
            let page = file_page(&text, parsed.offset as usize, limit as usize);
            Ok(Value::String(format!("[revision: {revision}]\n{page}")))
        })
        .await
        .map_err(|e| format!("Worker failed: {e}"))?
    }
}
