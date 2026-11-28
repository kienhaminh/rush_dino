use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    background_processes::{LogQuery, Stream, WaitQuery},
    caller::Caller,
    engine::background_processes::{ProcessLauncher, StartProcess},
    tool_registry::Tool,
};

/// In-process manager for server-owned background processes (`start`, `list`, `status`,
/// `logs`, `wait`, `stop`), replacing the CLI loopback for long-running servers and watchers.
pub struct BackgroundProcessTool {
    launcher: Arc<ProcessLauncher>,
}

impl BackgroundProcessTool {
    pub(crate) fn new(launcher: Arc<ProcessLauncher>) -> Self {
        Self { launcher }
    }
}

#[async_trait]
impl Tool for BackgroundProcessTool {
    fn name(&self) -> &str {
        "background_process"
    }

    fn description(&self) -> &str {
        "Start, list, inspect, read logs, wait on, or stop long-running background processes \
         (dev servers, watchers, long test runs) in your workspace under your shell fence and risk policy."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["start", "list", "status", "logs", "wait", "stop"],
                    "description": "Process lifecycle operation"
                },
                "command": { "type": "string", "description": "Shell command to run (required for start)" },
                "name": { "type": "string", "description": "Optional unique process name (start)" },
                "cwd": { "type": "string", "description": "Working directory relative to workspace or absolute (start)" },
                "max_lifetime_secs": { "type": "integer", "description": "Max lifetime in seconds (start)" },
                "id": { "type": "string", "description": "Process id or name (status, logs, wait, stop)" },
                "tail": { "type": "integer", "description": "Last N output lines (logs)" },
                "since": { "type": "integer", "description": "Line sequence cursor (logs, wait)" },
                "follow_for_secs": { "type": "integer", "description": "Wait up to N seconds for new logs (logs)" },
                "grep": { "type": "string", "description": "Regex filter (logs)" },
                "stream": { "type": "string", "enum": ["stdout", "stderr"], "description": "Output stream filter (logs)" },
                "for_output": { "type": "string", "description": "Regex line to wait for (wait)" },
                "timeout_secs": { "type": "integer", "description": "Wait timeout in seconds (wait)" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action is required".to_owned()))?;
        let caller = Caller::current();
        let caller_ref = caller.as_ref();

        let value = match action {
            "start" => {
                let command = args
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| AppError::Validation("command is required for start".into()))?;
                let view = self
                    .launcher
                    .start(
                        caller_ref,
                        StartProcess {
                            operation_id: None,
                            command,
                            cwd: args.get("cwd").and_then(Value::as_str).map(str::to_owned),
                            name: args.get("name").and_then(Value::as_str).map(str::to_owned),
                            max_lifetime_secs: args.get("max_lifetime_secs").and_then(Value::as_u64),
                        },
                    )
                    .await?;
                json!(view)
            }
            "list" => json!({ "items": self.launcher.processes.list(caller_ref) }),
            "status" => {
                let id = required_id(&args)?;
                json!(self.launcher.processes.get(caller_ref, &id)?)
            }
            "logs" => {
                let id = required_id(&args)?;
                let stream = match args.get("stream").and_then(Value::as_str) {
                    Some("stdout") => Some(Stream::Stdout),
                    Some("stderr") => Some(Stream::Stderr),
                    Some(other) => {
                        return Err(AppError::Validation(format!(
                            "stream must be stdout or stderr, not {other}"
                        )));
                    }
                    None => None,
                };
                let page = self
                    .launcher
                    .processes
                    .logs(
                        caller_ref,
                        &id,
                        LogQuery {
                            tail: args.get("tail").and_then(Value::as_u64).map(|n| n as usize),
                            since: args.get("since").and_then(Value::as_u64),
                            grep: args.get("grep").and_then(Value::as_str).map(str::to_owned),
                            stream,
                            follow_for_secs: args.get("follow_for_secs").and_then(Value::as_u64),
                        },
                    )
                    .await?;
                json!(page)
            }
            "wait" => {
                let id = required_id(&args)?;
                let outcome = self
                    .launcher
                    .processes
                    .wait(
                        caller_ref,
                        &id,
                        WaitQuery {
                            for_output: args
                                .get("for_output")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                            since: args.get("since").and_then(Value::as_u64),
                            timeout_secs: args.get("timeout_secs").and_then(Value::as_u64),
                        },
                    )
                    .await?;
                json!(outcome)
            }
            "stop" => {
                let id = required_id(&args)?;
                json!(self.launcher.processes.stop(caller_ref, &id).await?)
            }
            other => return Err(AppError::Validation(format!("unknown action: {other}"))),
        };

        serde_json::to_string_pretty(&value).map_err(|e| AppError::Agent(e.to_string()))
    }
}

fn required_id(args: &Value) -> Result<String> {
    args.get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::Validation("id is required".to_owned()))
}
