//! Claude Code in headless stream-json mode. With a permission handler, prompts arrive as
//! `control_request`/`can_use_tool` on stdout and are answered on stdin; without one the agent
//! runs without asking.
use std::{ffi::OsString, path::Path, process::Stdio, sync::Arc, time::Duration};

use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::mpsc,
    task::JoinSet,
};

use rushdino_agent::{seatbelt, CodingAgentOutcome, CodingAgentTask};
use rushdino_common::{init, AppError, Result};

use rushdino_agent::system_broker::ToolPermission;

const TOOLS: &str = "Read,Edit,Write,Glob,Grep,Bash";
const EXIT_GRACE: Duration = Duration::from_secs(10);
const MAX_RESULT_CHARS: usize = 12_000;
const MAX_ACTIVITY: usize = 60;
const MAX_ACTIVITY_CHARS: usize = 160;
const STDERR_TAIL_BYTES: usize = 2_000;

#[derive(Default)]
struct RunState {
    session_id: Option<String>,
    last_text: Option<String>,
    result: Option<String>,
    is_error: bool,
    activity: Vec<String>,
}

pub(super) async fn run(
    binary: &Path,
    child_path: OsString,
    cwd: &Path,
    task: &CodingAgentTask,
) -> Result<CodingAgentOutcome> {
    let permissions = task.permission.clone();
    let mut command = if seatbelt::available() {
        let fence = seatbelt::Fence::for_coding_agent(cwd, &init::canonical_home_dir());
        seatbelt::fenced_command(binary, &fence)
    } else {
        Command::new(binary)
    };
    command.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
    ]);
    if permissions.is_some() {
        command.args([
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            "acceptEdits",
        ]);
    } else {
        command.args(["--permission-mode", "bypassPermissions"]);
    }
    command.args([
        "--tools",
        TOOLS,
        "--setting-sources",
        "",
        "--strict-mcp-config",
    ]);
    if let Some(session_id) = &task.resume_session_id {
        command.args(["--resume", session_id]);
    }
    command
        .current_dir(cwd)
        .env("PATH", child_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);

    let mut child = command
        .spawn()
        .map_err(|err| AppError::Agent(format!("failed to start Claude Code: {err}")))?;
    let group = ProcessGroup(child.id());
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(AppError::Agent("Claude Code stdio unavailable".to_owned()));
    };

    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(write_lines(stdin, rx));
    let stderr_tail = tokio::spawn(read_tail(stderr));
    let _ = tx.send(
        json!({"type": "user", "message": {"role": "user", "content": task.prompt}}).to_string(),
    );

    let mut state = RunState::default();
    let finished = tokio::time::timeout(
        Duration::from_secs(task.timeout_secs),
        read_events(stdout, &tx, permissions, &mut state),
    )
    .await;
    drop(tx);
    let _ = writer.await;

    match finished {
        Err(_) => {
            return Ok(outcome(
                state,
                true,
                format!("Claude Code timed out after {}s", task.timeout_secs),
            ))
        }
        Ok(Err(err)) => return Err(err),
        Ok(Ok(())) => {}
    }

    let status = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
    let Some(result) = state.result.take() else {
        drop(group);
        let tail = tokio::time::timeout(EXIT_GRACE, stderr_tail)
            .await
            .ok()
            .and_then(|tail| tail.ok())
            .unwrap_or_default();
        let status = match status {
            Ok(Ok(status)) => status.to_string(),
            _ => "still running".to_owned(),
        };
        return Err(AppError::Agent(format!(
            "Claude Code exited without a result ({status}): {}",
            tail.trim()
        )));
    };
    let is_error = state.is_error;
    Ok(outcome(state, is_error, result))
}

fn outcome(state: RunState, is_error: bool, result: String) -> CodingAgentOutcome {
    let result = if result.trim().is_empty() {
        state.last_text.unwrap_or_default()
    } else {
        result
    };
    CodingAgentOutcome {
        agent_session_id: state.session_id,
        is_error,
        result: truncate(&result, MAX_RESULT_CHARS),
        activity: state.activity,
    }
}

async fn read_events(
    stdout: ChildStdout,
    tx: &mpsc::UnboundedSender<String>,
    permissions: Option<Arc<dyn ToolPermission>>,
    state: &mut RunState,
) -> Result<()> {
    let mut lines = BufReader::new(stdout).lines();
    let mut pending = JoinSet::new();
    while let Some(line) = lines.next_line().await.map_err(AppError::Io)? {
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(id) = event["session_id"].as_str() {
            state.session_id = Some(id.to_owned());
        }
        match event["type"].as_str() {
            Some("assistant") => record_assistant(&event, state),
            Some("control_request") => {
                answer_control(event, tx, permissions.as_ref(), &mut pending);
            }
            Some("result") => {
                state.is_error = event["is_error"].as_bool().unwrap_or(false)
                    || event["subtype"].as_str().is_some_and(|s| s != "success");
                state.result = Some(event["result"].as_str().unwrap_or_default().to_owned());
                break;
            }
            _ => {}
        }
    }
    pending.shutdown().await;
    Ok(())
}

fn record_assistant(event: &Value, state: &mut RunState) {
    let Some(blocks) = event["message"]["content"].as_array() else {
        return;
    };
    for block in blocks {
        match block["type"].as_str() {
            Some("text") => {
                if let Some(text) = block["text"].as_str().filter(|t| !t.trim().is_empty()) {
                    state.last_text = Some(text.to_owned());
                }
            }
            Some("tool_use") => {
                let line = describe_tool_use(block);
                tracing::info!(agent = "claude-code", activity = %line, "coding agent tool use");
                if state.activity.len() < MAX_ACTIVITY {
                    state.activity.push(line);
                }
            }
            _ => {}
        }
    }
}

fn describe_tool_use(block: &Value) -> String {
    let name = block["name"].as_str().unwrap_or("tool");
    let input = &block["input"];
    let detail = ["command", "file_path", "pattern", "path"]
        .iter()
        .find_map(|key| input[*key].as_str());
    let line = match detail {
        Some(detail) => format!("{name}: {detail}"),
        None => name.to_owned(),
    };
    truncate(&line.replace('\n', " "), MAX_ACTIVITY_CHARS)
}

fn answer_control(
    event: Value,
    tx: &mpsc::UnboundedSender<String>,
    permissions: Option<&Arc<dyn ToolPermission>>,
    pending: &mut JoinSet<()>,
) {
    let request_id = event["request_id"].as_str().unwrap_or_default().to_owned();
    let request = &event["request"];
    let Some(permissions) = permissions.filter(|_| request["subtype"] == "can_use_tool") else {
        let _ = tx.send(
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "error",
                    "request_id": request_id,
                    "error": "unsupported control request",
                },
            })
            .to_string(),
        );
        return;
    };
    let tool = request["tool_name"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned();
    let input = request["input"].clone();
    let tx = tx.clone();
    let permissions = permissions.clone();
    pending.spawn(async move {
        let decision = match permissions.decide(&tool, &input).await {
            Ok(()) => json!({"behavior": "allow", "updatedInput": input}),
            Err(reason) => json!({"behavior": "deny", "message": reason}),
        };
        let _ = tx.send(
            json!({
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": request_id,
                    "response": decision,
                },
            })
            .to_string(),
        );
    });
}

async fn write_lines(mut stdin: ChildStdin, mut rx: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = rx.recv().await {
        let written = async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            stdin.flush().await
        };
        if written.await.is_err() {
            break;
        }
    }
}

async fn read_tail(mut stderr: impl AsyncRead + Unpin) -> String {
    let mut tail = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(read) = stderr.read(&mut buf).await {
        if read == 0 {
            break;
        }
        tail.extend_from_slice(&buf[..read]);
        if tail.len() > STDERR_TAIL_BYTES {
            tail.drain(..tail.len() - STDERR_TAIL_BYTES);
        }
    }
    String::from_utf8_lossy(&tail).into_owned()
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str(" …(truncated)");
    out
}

/// Kills the agent and every process it started when the run ends or is aborted.
struct ProcessGroup(Option<u32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.and_then(|pid| i32::try_from(pid).ok()) {
            // SAFETY: killpg only sends a signal; the group id is the child's pid.
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
    }
}
