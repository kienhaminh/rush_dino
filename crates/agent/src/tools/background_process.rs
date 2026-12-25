use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use super::require_non_empty;
use crate::{
    background_processes::{LogQuery, Stream, WaitQuery},
    caller::Caller,
    engine::background_processes::{ProcessLauncher, StartProcess},
    tool_contract::{snake_case_keys, ToolContext},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundProcessAction {
    Start,
    List,
    Status,
    Logs,
    Wait,
    Stop,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogStreamArg {
    Stdout,
    Stderr,
}

impl From<LogStreamArg> for Stream {
    fn from(stream: LogStreamArg) -> Self {
        match stream {
            LogStreamArg::Stdout => Self::Stdout,
            LogStreamArg::Stderr => Self::Stderr,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct BackgroundProcessArgs {
    pub command: Option<String>,
    pub cwd: Option<String>,
    #[serde(flatten)]
    pub process: ProcessOptions,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcessOptions {
    pub action: BackgroundProcessAction,
    /// Optional unique process name for start
    pub name: Option<String>,
    /// Max lifetime in seconds (`start`)
    pub max_lifetime_secs: Option<u64>,
    /// Process id or name (`status`, `logs`, `wait`, `stop`)
    pub id: Option<String>,
    /// Last N output lines (`logs`)
    pub tail: Option<u64>,
    /// Line sequence cursor (`logs`, `wait`)
    pub since: Option<u64>,
    /// Wait up to N seconds for new logs (`logs`)
    pub follow_for_secs: Option<u64>,
    /// Regex filter (`logs`)
    pub grep: Option<String>,
    /// Output stream filter (`logs`)
    pub stream: Option<LogStreamArg>,
    /// Regex line to wait for (`wait`)
    pub for_output: Option<String>,
    /// Wait timeout in seconds (`wait`)
    pub timeout_secs: Option<u64>,
}

/// Helper for server-owned background processes (`start`, `list`, `status`,
/// `logs`, `wait`, `stop`), invoked through `bash.process`.
pub(crate) async fn run_process(
    launcher: &ProcessLauncher,
    ctx: &ToolContext,
    args: BackgroundProcessArgs,
) -> Result<Value> {
    if ctx.actor_id.is_empty() {
        return Err(AppError::Validation(
            "background process tools require an identified bot".into(),
        ));
    }
    let caller = Caller::from_context(ctx);
    let caller_ref = caller.as_ref();

    let BackgroundProcessArgs {
        command,
        cwd,
        process: args,
    } = args;
    match args.action {
        BackgroundProcessAction::Start => {
            let command = command
                .ok_or_else(|| AppError::Validation("command is required for start".into()))?;
            crate::shell_runner::check_server_coding_cli(&command)?;
            let view = launcher
                .start(
                    caller_ref,
                    StartProcess {
                        operation_id: None,
                        command,
                        cwd,
                        name: args.name,
                        max_lifetime_secs: args.max_lifetime_secs,
                        idle_timeout_secs: None,
                    },
                )
                .await?;
            Ok(json!(view))
        }
        BackgroundProcessAction::List => {
            Ok(json!({ "items": launcher.processes.list(caller_ref) }))
        }
        BackgroundProcessAction::Status => {
            let id = require_non_empty(args.id, "id")?;
            Ok(json!(
                launcher.processes.get_observed(caller_ref, &id).await?
            ))
        }
        BackgroundProcessAction::Logs => {
            let id = require_non_empty(args.id, "id")?;
            let page = launcher
                .processes
                .logs(
                    caller_ref,
                    &id,
                    LogQuery {
                        tail: args.tail.map(|n| n as usize),
                        since: args.since,
                        grep: args.grep,
                        stream: args.stream.map(Stream::from),
                        follow_for_secs: args.follow_for_secs,
                    },
                )
                .await?;
            Ok(json!(page))
        }
        BackgroundProcessAction::Wait => {
            let id = require_non_empty(args.id, "id")?;
            let outcome = launcher
                .processes
                .wait(
                    caller_ref,
                    &id,
                    WaitQuery {
                        for_output: args.for_output,
                        since: args.since,
                        timeout_secs: args.timeout_secs,
                    },
                )
                .await?;
            Ok(json!(outcome))
        }
        BackgroundProcessAction::Stop => {
            let id = require_non_empty(args.id, "id")?;
            Ok(json!(launcher.processes.stop(caller_ref, &id).await?))
        }
    }
}

/// Render process records using the same snake_case contract as the legacy tool.
pub(crate) fn format_result(value: Value) -> String {
    snake_case_keys(value).to_string()
}
