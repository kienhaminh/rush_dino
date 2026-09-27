use std::{collections::BTreeMap, time::Duration};

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{
    parse_arguments,
    process::{Launch as Validated, TERMINAL},
    tasks::task_not_found,
    CommandHandler, Invocation, TaskBinding,
};

const MAX_ARGV: usize = 1024;
const TIMEOUT_DEFAULT_MS: u64 = 5 * 60 * 1000;
const TIMEOUT_MAX_MS: u64 = 30 * 60 * 1000;
const WAIT_DEFAULT_MS: u64 = 10_000;
const WAIT_MAX_MS: u64 = 30_000;
const RESERVED_ENV: [&str; 3] = ["HOME", "TMPDIR", "PATH"];
const RESERVED_ENV_PREFIXES: [&str; 3] = ["DYLD_", "LD_", "RUSHDINO_"];

pub(super) struct Launch;
pub(super) struct Get;
pub(super) struct Wait;

fn owner<'a>(call: &'a Invocation<'_>) -> Result<&'a TaskBinding, CommandError> {
    call.task.ok_or_else(|| task_not_found("none"))
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Oneshot,
    Session,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LaunchArgs {
    workspace_id: String,
    argv: Vec<String>,
    cwd: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    timeout_ms: Option<u64>,
    mode: Mode,
}

fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !RESERVED_ENV.contains(&name)
        && !RESERVED_ENV_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn validate(args: &LaunchArgs) -> Result<u64, CommandError> {
    if args.argv.is_empty() || args.argv.len() > MAX_ARGV || args.argv[0].is_empty() {
        return Err(CommandError::invalid(format!(
            "argv must hold 1-{MAX_ARGV} items and a program"
        )));
    }
    if args.argv.iter().any(|a| a.contains('\0')) {
        return Err(CommandError::invalid("argv items cannot contain NUL"));
    }
    if let Some((name, _)) = args
        .env
        .iter()
        .find(|(name, value)| !valid_env_name(name) || value.contains('\0'))
    {
        return Err(CommandError::invalid(format!(
            "env {name} is invalid or reserved; HOME, TMPDIR, PATH, DYLD_*, LD_* and RUSHDINO_* are set by the runtime"
        )));
    }
    let timeout = args.timeout_ms.unwrap_or(TIMEOUT_DEFAULT_MS);
    if !(1..=TIMEOUT_MAX_MS).contains(&timeout) {
        return Err(CommandError::invalid(format!(
            "timeoutMs must be 1-{TIMEOUT_MAX_MS}"
        )));
    }
    Ok(timeout)
}

#[async_trait]
impl CommandHandler for Launch {
    fn command_id(&self) -> &'static str {
        "exec.process"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn execution_id(&self, data: &Value) -> Option<String> {
        data["executionId"].as_str().map(str::to_owned)
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: LaunchArgs = parse_arguments(arguments)?;
        if args.mode == Mode::Session {
            return Err(CommandError::new(
                ErrorCode::CommandUnavailable,
                "interactive sessions are not available; launch a oneshot process",
            ));
        }
        let timeout_ms = validate(&args)?;
        let task = owner(call)?;
        if call.runtime.kill_switch.engaged() {
            return Err(CommandError::new(
                ErrorCode::Halted,
                "the kill switch is engaged; no process is launched until the operator releases it",
            ));
        }
        let (Some(invocation), Some((request_id, digest))) = (call.invocation_id, call.request)
        else {
            return Err(task_not_found("none"));
        };
        let (workspace, cwd, relative_cwd) = call
            .processes
            .resolve(task, &args.workspace_id, args.cwd.as_deref())
            .await?;
        call.processes
            .launch(
                task,
                invocation,
                (request_id, digest),
                &args.workspace_id,
                &Validated {
                    workspace,
                    cwd,
                    relative_cwd,
                    argv: args.argv,
                    env: args.env,
                    timeout_ms,
                },
            )
            .await
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetArgs {
    execution_id: String,
    #[serde(default)]
    stdout_offset: u64,
    #[serde(default)]
    stderr_offset: u64,
    max_bytes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WaitArgs {
    execution_id: String,
    #[serde(default)]
    cursor: i64,
    timeout_ms: Option<u64>,
    #[serde(default)]
    stdout_offset: u64,
    #[serde(default)]
    stderr_offset: u64,
    max_bytes: Option<u64>,
}

#[async_trait]
impl CommandHandler for Get {
    fn command_id(&self) -> &'static str {
        "execution.get"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: GetArgs = parse_arguments(arguments)?;
        let task = owner(call)?;
        let row = call
            .processes
            .store
            .owned(&args.execution_id, &task.task_id)
            .await?;
        call.processes.snapshot(
            &row,
            (args.stdout_offset, args.stderr_offset),
            args.max_bytes,
        )
    }
}

#[async_trait]
impl CommandHandler for Wait {
    fn command_id(&self) -> &'static str {
        "execution.wait"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    /// Returns once the version passes `cursor` or the bounded timeout
    /// elapses; waiting never touches the process or its deadline.
    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: WaitArgs = parse_arguments(arguments)?;
        let timeout = args.timeout_ms.unwrap_or(WAIT_DEFAULT_MS);
        if timeout > WAIT_MAX_MS {
            return Err(CommandError::invalid(format!(
                "timeoutMs must be at most {WAIT_MAX_MS}"
            )));
        }
        let task = owner(call)?;
        let store = &call.processes.store;
        let mut changes = store.subscribe();
        let until = tokio::time::Instant::now() + Duration::from_millis(timeout);
        let (row, timed_out) = loop {
            let row = store.owned(&args.execution_id, &task.task_id).await?;
            let version: i64 = row.get("version");
            let state: String = row.get("state");
            if version > args.cursor || TERMINAL.contains(&state.as_str()) && version >= args.cursor
            {
                break (row, false);
            }
            if tokio::time::timeout_at(until, changes.changed())
                .await
                .is_err()
            {
                break (row, true);
            }
        };
        let mut snapshot = call.processes.snapshot(
            &row,
            (args.stdout_offset, args.stderr_offset),
            args.max_bytes,
        )?;
        snapshot["timedOut"] = json!(timed_out);
        snapshot["cursor"] = snapshot["version"].clone();
        Ok(snapshot)
    }
}
