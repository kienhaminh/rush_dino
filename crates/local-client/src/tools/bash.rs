use std::time::Duration;

use async_trait::async_trait;
use rushdino_client_rpc::RemoteToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::registry::{LocalTool, LocalToolContext};

#[derive(Deserialize)]
struct Args {
    command: String,
    cwd: Option<String>,
    timeout_seconds: Option<u64>,
}

pub struct BashTool;

#[async_trait]
impl LocalTool for BashTool {
    fn spec(&self) -> RemoteToolSpec {
        RemoteToolSpec {
            name: "bash".into(),
            description: "Execute a shell command directly on the operator's local computer (supports optional cwd and timeout_seconds).".into(),
            parameters: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["command"],
                "properties": {
                    "command": { "type": "string", "description": "Shell command to execute locally." },
                    "cwd": { "type": ["string", "null"], "description": "Optional absolute or ~/ working directory." },
                    "timeout_seconds": { "type": ["integer", "null"], "minimum": 1, "maximum": 3600, "description": "Optional timeout in seconds (default 120)." }
                }
            }),
            category: Some("runtime".into()),
            concurrency_safe: false,
            timeout_secs: Some(120),
        }
    }

    async fn execute(&self, ctx: &LocalToolContext, args: Value) -> Result<Value, String> {
        let parsed: Args =
            serde_json::from_value(args).map_err(|e| format!("Invalid arguments: {e}"))?;
        let cwd = ctx
            .policy
            .check_shell_command(&parsed.command, parsed.cwd.as_deref())?;
        let timeout_secs = parsed
            .timeout_seconds
            .unwrap_or(ctx.policy.default_shell_timeout_secs)
            .clamp(1, ctx.policy.max_shell_timeout_secs);

        #[cfg(unix)]
        let mut cmd = {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(&parsed.command);
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(&parsed.command);
            c
        };

        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        } else if let Some(home) = ctx.policy.home_dir.as_deref() {
            if home.is_dir() {
                cmd.current_dir(home);
            }
        }
        cmd.kill_on_drop(true);

        let output = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                return Err("Local command cancelled".to_owned());
            }
            res = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output()) => {
                match res {
                    Ok(Ok(out)) => out,
                    Ok(Err(e)) => return Err(format!("Failed to execute local command: {e}")),
                    Err(_) => return Err(format!("Local command timed out after {timeout_secs}s")),
                }
            }
        };

        let stdout = cap_utf8(&output.stdout, ctx.policy.max_shell_output_bytes);
        let stderr = cap_utf8(&output.stderr, ctx.policy.max_shell_output_bytes);
        let code = output.status.code().unwrap_or(-1);

        let mut text = format!("exit_code: {code}");
        if !stdout.is_empty() {
            text.push_str("\nstdout:\n");
            text.push_str(&stdout);
        }
        if !stderr.is_empty() {
            text.push_str("\nstderr:\n");
            text.push_str(&stderr);
        }
        if output.status.success() {
            Ok(Value::String(text))
        } else {
            Err(text)
        }
    }
}

fn cap_utf8(bytes: &[u8], max_bytes: usize) -> String {
    if bytes.len() <= max_bytes {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let slice = &bytes[..max_bytes];
    let mut s = String::from_utf8_lossy(slice).into_owned();
    s.push_str("\n[truncated]");
    s
}
