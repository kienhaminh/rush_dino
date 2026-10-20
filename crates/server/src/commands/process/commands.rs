use std::{collections::BTreeMap, time::Duration};

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{reason, Launch as Validated, TERMINAL};
use crate::commands::{
    parse_arguments, task::task_not_found, CommandHandler, Invocation, TaskBinding,
};

const MAX_ARGV: usize = 1024;
const TIMEOUT_DEFAULT_MS: u64 = 5 * 60 * 1000;
const TIMEOUT_MAX_MS: u64 = 30 * 60 * 1000;
const WAIT_DEFAULT_MS: u64 = 10_000;
const WAIT_MAX_MS: u64 = 30_000;
const RESERVED_ENV: [&str; 3] = ["HOME", "TMPDIR", "PATH"];
const RESERVED_ENV_PREFIXES: [&str; 3] = ["DYLD_", "LD_", "RUSHDINO_"];

pub(crate) struct Launch;
pub(crate) struct Get;
pub(crate) struct Wait;
pub(crate) struct Input;
pub(crate) struct Cancel;

const CANCEL_NOTE_MAX: usize = 200;

fn owner<'a>(call: &'a Invocation<'_>) -> Result<&'a TaskBinding, CommandError> {
    call.task.ok_or_else(|| task_not_found("none"))
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Oneshot,
    Session,
    Pty,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LaunchArgs {
    workspace_id: String,
    argv: Vec<String>,
    cwd: Option<String>,
    env: Option<BTreeMap<String, String>>,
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

/// Checks argv, environment overrides and timeout; returns the timeout.
pub(crate) fn validate(
    argv: &[String],
    env: &BTreeMap<String, String>,
    timeout_ms: Option<u64>,
) -> Result<u64, CommandError> {
    if argv.is_empty() || argv.len() > MAX_ARGV || argv[0].is_empty() {
        return Err(CommandError::invalid(format!(
            "argv must hold 1-{MAX_ARGV} items and a program"
        )));
    }
    if argv.iter().any(|a| a.contains('\0')) {
        return Err(CommandError::invalid("argv items cannot contain NUL"));
    }
    if let Some((name, _)) = env
        .iter()
        .find(|(name, value)| !valid_env_name(name) || value.contains('\0'))
    {
        return Err(CommandError::invalid(format!(
            "env {name} is invalid or reserved; HOME, TMPDIR, PATH, DYLD_*, LD_* and RUSHDINO_* are set by the runtime"
        )));
    }
    let timeout = timeout_ms.unwrap_or(TIMEOUT_DEFAULT_MS);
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
        let env = args.env.unwrap_or_default();
        if args.mode == Mode::Pty {
            return Err(CommandError::new(
                ErrorCode::CommandUnavailable,
                "pty mode is not available; a session has piped stdin, stdout and stderr only",
            )
            .with_details(json!({"mode": "pty", "supported": ["oneshot", "session"]})));
        }
        let timeout_ms = validate(&args.argv, &env, args.timeout_ms)?;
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
        let task_deadline = task_deadline(call, task).await?;
        let data = call
            .processes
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
                    env,
                    timeout_ms,
                    session: args.mode == Mode::Session,
                    task_deadline,
                    script: None,
                    outputs: None,
                },
            )
            .await?;
        if let Some(id) = data["executionId"].as_str() {
            if let Some(reason) = fenced(call, task).await {
                call.processes.stop(&task.task_id, id, reason, None).await?;
            }
        }
        Ok(data)
    }
}

pub(crate) async fn task_deadline(
    call: &Invocation<'_>,
    task: &TaskBinding,
) -> Result<chrono::DateTime<chrono::Utc>, CommandError> {
    let deadline: String = sqlx::query_scalar("SELECT deadline_at FROM command_tasks WHERE id = ?")
        .bind(&task.task_id)
        .fetch_one(call.tasks.pool())
        .await
        .map_err(|error| {
            tracing::error!(%error, "task deadline lookup failed");
            CommandError::new(ErrorCode::ExecutionFailed, "task lookup failed")
        })?;
    Ok(chrono::DateTime::parse_from_rfc3339(&deadline)
        .map(|d| d.with_timezone(&chrono::Utc))
        .unwrap_or_else(|_| chrono::Utc::now()))
}

/// A stop trigger that fired while a launch was in flight: the launch is
/// stopped rather than left outside the stop.
pub(crate) async fn fenced(call: &Invocation<'_>, task: &TaskBinding) -> Option<&'static str> {
    if call.runtime.kill_switch.engaged() {
        return Some(reason::KILL_SWITCH);
    }
    let error = call
        .tasks
        .check_live(task, crate::commands::task::Access::Admit)
        .await
        .err()?;
    Some(if error.details["state"] == "expired" {
        reason::DEADLINE
    } else {
        reason::GRANT_REVOKED
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetArgs {
    execution_id: String,
    stdout_offset: Option<u64>,
    stderr_offset: Option<u64>,
    max_bytes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WaitArgs {
    execution_id: String,
    cursor: Option<i64>,
    timeout_ms: Option<u64>,
    stdout_offset: Option<u64>,
    stderr_offset: Option<u64>,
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
        let offsets = (
            args.stdout_offset.unwrap_or_default(),
            args.stderr_offset.unwrap_or_default(),
        );
        let task = owner(call)?;
        if args.execution_id == task.task_id {
            return task_view(call, &task.task_id).await;
        }
        let row = call
            .processes
            .store
            .owned(&args.execution_id, &task.task_id)
            .await?;
        call.processes.describe(&row, offsets, args.max_bytes).await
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

    /// Returns once the version passes `cursor`, a session writes past the
    /// given offsets, or the bounded timeout elapses; waiting never touches
    /// the process or its deadline.
    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: WaitArgs = parse_arguments(arguments)?;
        let cursor = args.cursor.unwrap_or_default();
        let offsets = (
            args.stdout_offset.unwrap_or_default(),
            args.stderr_offset.unwrap_or_default(),
        );
        let timeout = args.timeout_ms.unwrap_or(WAIT_DEFAULT_MS);
        if timeout > WAIT_MAX_MS {
            return Err(CommandError::invalid(format!(
                "timeoutMs must be at most {WAIT_MAX_MS}"
            )));
        }
        let task = owner(call)?;
        if args.execution_id == task.task_id {
            return wait_task(call, &task.task_id, cursor, timeout).await;
        }
        let store = &call.processes.store;
        let mut changes = store.subscribe();
        let until = tokio::time::Instant::now() + Duration::from_millis(timeout);
        let (row, timed_out) = loop {
            let row = store.owned(&args.execution_id, &task.task_id).await?;
            let version: i64 = row.get("version");
            let state: String = row.get("state");
            let output = row.get::<String, _>("mode") == "session"
                && (row.get::<i64, _>("stdout_bytes") > offset(offsets.0)
                    || row.get::<i64, _>("stderr_bytes") > offset(offsets.1));
            if version > cursor || TERMINAL.contains(&state.as_str()) && version >= cursor || output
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
        let mut snapshot = call
            .processes
            .describe(&row, offsets, args.max_bytes)
            .await?;
        snapshot["timedOut"] = json!(timed_out);
        snapshot["cursor"] = snapshot["version"].clone();
        Ok(snapshot)
    }
}

async fn task_view(call: &Invocation<'_>, task_id: &str) -> Result<Value, CommandError> {
    let service = call.processes.service().ok_or_else(|| {
        CommandError::new(ErrorCode::ExecutionFailed, "the task view is unavailable")
    })?;
    service.task_view(task_id).await
}

/// The task's own lifecycle: returns once its version passes `cursor` or
/// the bounded timeout elapses.
async fn wait_task(
    call: &Invocation<'_>,
    task_id: &str,
    cursor: i64,
    timeout: u64,
) -> Result<Value, CommandError> {
    let until = tokio::time::Instant::now() + Duration::from_millis(timeout);
    let timed_out = loop {
        let version: i64 = sqlx::query_scalar("SELECT version FROM command_tasks WHERE id = ?")
            .bind(task_id)
            .fetch_one(call.tasks.pool())
            .await
            .map_err(|error| {
                tracing::error!(%error, "task lookup failed");
                CommandError::new(ErrorCode::ExecutionFailed, "task lookup failed")
            })?;
        if version > cursor {
            break false;
        }
        if tokio::time::Instant::now() >= until {
            break true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let mut view = task_view(call, task_id).await?;
    view["timedOut"] = json!(timed_out);
    view["cursor"] = view["version"].clone();
    Ok(view)
}

fn offset(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InputArgs {
    execution_id: String,
    session_id: String,
    data: Option<String>,
    encoding: Option<Encoding>,
    close_input: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Encoding {
    #[default]
    Utf8,
    Base64,
}

#[async_trait]
impl CommandHandler for Input {
    fn command_id(&self) -> &'static str {
        "execution.input"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let args: InputArgs = parse_arguments(arguments)?;
        let text = args.data.unwrap_or_default();
        let close_input = args.close_input.unwrap_or_default();
        let data = match args.encoding.unwrap_or_default() {
            Encoding::Utf8 => text.into_bytes(),
            Encoding::Base64 => STANDARD.decode(&text).map_err(|_| {
                CommandError::new(ErrorCode::InvalidEncoding, "data is not valid base64")
            })?,
        };
        if data.is_empty() && !close_input {
            return Err(CommandError::invalid("give data, closeInput or both"));
        }
        let task = owner(call)?;
        if call.runtime.kill_switch.engaged() {
            return Err(CommandError::new(
                ErrorCode::Halted,
                "the kill switch is engaged; no input is delivered",
            ));
        }
        call.processes
            .input(
                task,
                call.request_id,
                (&args.execution_id, &args.session_id),
                data,
                close_input,
            )
            .await
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelArgs {
    execution_id: String,
    reason: Option<String>,
}

#[async_trait]
impl CommandHandler for Cancel {
    fn command_id(&self) -> &'static str {
        "execution.cancel"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn needs_admission(&self) -> bool {
        false
    }

    /// A stop still in progress is pending work.
    fn execution_id(&self, data: &Value) -> Option<String> {
        (data["state"] == "cancel_requested")
            .then(|| data["executionId"].as_str().map(str::to_owned))
            .flatten()
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: CancelArgs = parse_arguments(arguments)?;
        if args
            .reason
            .as_ref()
            .is_some_and(|r| r.chars().count() > CANCEL_NOTE_MAX)
        {
            return Err(CommandError::invalid(format!(
                "reason is at most {CANCEL_NOTE_MAX} characters"
            )));
        }
        let task = owner(call)?;
        call.processes
            .cancel(task, &args.execution_id, args.reason.as_deref())
            .await
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
