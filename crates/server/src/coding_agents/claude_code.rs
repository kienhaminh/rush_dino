//! Claude Code in headless stream-json mode. With a permission handler, prompts arrive as
//! `control_request`/`can_use_tool` on stdout and are answered on stdin; without one the agent
//! runs without asking.
use std::{
    collections::HashMap, ffi::OsString, path::Path, process::Stdio, sync::Arc, time::Duration,
};

use serde_json::{json, Value};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, Command},
    sync::mpsc,
    task::{JoinHandle, JoinSet},
};

use rushdino_agent::{
    coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink},
    seatbelt, CodingAgentOutcome, CodingAgentTask,
};
use rushdino_common::{init, AppError, Result};

use super::{claude_hooks::HookSession, stream::JsonLines};
use rushdino_agent::system_broker::ToolPermission;

const TOOLS: &str = "Read,Edit,Write,Glob,Grep,Bash";
const EXIT_GRACE: Duration = Duration::from_secs(10);
const MAX_RESULT_CHARS: usize = 12_000;
const MAX_ACTIVITY: usize = 60;
const MAX_ACTIVITY_CHARS: usize = 160;
const MAX_EVENT_DETAIL_CHARS: usize = 800;
const STDERR_TAIL_BYTES: usize = 2_000;

#[derive(Default)]
struct RunState {
    session_id: Option<String>,
    last_text: Option<String>,
    result: Option<String>,
    is_error: bool,
    activity: Vec<String>,
    tool_names: HashMap<String, String>,
}

pub(super) async fn run(
    binary: &Path,
    child_path: OsString,
    cwd: &Path,
    task: &CodingAgentTask,
) -> Result<CodingAgentOutcome> {
    let permissions = task.permission.clone();
    let mut hooks = if let Some(sink) = &task.events {
        match HookSession::new(cwd) {
            Ok(hooks) => Some(hooks),
            Err(_) => {
                sink.record(CodingAgentEvent {
                    kind: CodingAgentEventKind::Coverage,
                    detail: Some(
                        "Claude hook observer unavailable; stream observation only".into(),
                    ),
                    ..Default::default()
                });
                None
            }
        }
    } else {
        None
    };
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
    if let Some(hooks) = &hooks {
        command
            .arg("--settings")
            .arg(hooks.settings_json().to_string());
    }
    if let Some(session_id) = &task.resume_session_id {
        command.args(["--resume", session_id]);
    }
    command
        .current_dir(cwd)
        .envs(task.env.iter().map(|(name, value)| (name, value)))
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
    let mut group = ProcessGroup(child.id());
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(AppError::Agent("Claude Code stdio unavailable".to_owned()));
    };

    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let mut writer = tokio::spawn(write_lines(stdin, rx));
    let mut stderr_tail = tokio::spawn(read_tail(stderr));
    let _ = tx.send(
        json!({"type": "user", "message": {"role": "user", "content": task.prompt}}).to_string(),
    );

    let mut state = RunState::default();
    let events = task.events.clone();
    let finished = tokio::time::timeout(
        Duration::from_secs(task.timeout_secs),
        read_events(
            stdout,
            tx,
            permissions,
            events.clone(),
            &mut hooks,
            &mut state,
        ),
    )
    .await;
    drain_hooks(&mut hooks, events.as_deref());

    match finished {
        Err(_) => {
            stop_group(&mut group, &mut child, &mut writer).await;
            return Ok(outcome(
                state,
                true,
                format!("Claude Code timed out after {}s", task.timeout_secs),
            ));
        }
        Ok(Err(err)) => {
            stop_group(&mut group, &mut child, &mut writer).await;
            return Err(err);
        }
        Ok(Ok(())) => {}
    }

    match tokio::time::timeout(EXIT_GRACE, &mut writer).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            group.terminate();
            let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
            return Err(AppError::Agent(format!(
                "Claude Code input writer failed: {err}"
            )));
        }
        Err(_) => {
            stop_group(&mut group, &mut child, &mut writer).await;
            return Ok(outcome(
                state,
                true,
                "Claude Code did not finish writing its input".to_owned(),
            ));
        }
    }

    let status = match tokio::time::timeout(EXIT_GRACE, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(err)) => {
            group.terminate();
            return Err(AppError::Io(err));
        }
        Err(_) => {
            group.terminate();
            return Ok(outcome(
                state,
                true,
                "Claude Code did not exit after completing its stream".to_owned(),
            ));
        }
    };
    group.terminate();
    drain_hooks(&mut hooks, events.as_deref());
    let tail = tokio::time::timeout(EXIT_GRACE, &mut stderr_tail)
        .await
        .ok()
        .and_then(|tail| tail.ok())
        .unwrap_or_default();
    let Some(result) = state.result.take() else {
        return Err(AppError::Agent(format!(
            "Claude Code exited without a result ({status}): {}",
            tail.trim()
        )));
    };
    if !status.success() {
        let result = format!("Claude Code exited with {status}: {result}");
        return Ok(outcome(state, true, result));
    }
    let is_error = state.is_error;
    Ok(outcome(state, is_error, result))
}

async fn stop_group(
    group: &mut ProcessGroup,
    child: &mut tokio::process::Child,
    writer: &mut JoinHandle<()>,
) {
    group.terminate();
    writer.abort();
    let _ = writer.await;
    let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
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

async fn read_events<R: AsyncRead + Unpin>(
    stdout: R,
    tx: mpsc::UnboundedSender<String>,
    permissions: Option<Arc<dyn ToolPermission>>,
    events: Option<Arc<dyn CodingAgentEventSink>>,
    hooks: &mut Option<HookSession>,
    state: &mut RunState,
) -> Result<()> {
    let mut lines = JsonLines::new(stdout);
    let mut poll = tokio::time::interval(Duration::from_millis(100));
    let mut pending = JoinSet::new();
    let mut tx = Some(tx);
    loop {
        let frame = tokio::select! {
            frame = lines.next() => frame.map_err(AppError::Io)?,
            _ = poll.tick(), if hooks.is_some() => {
                drain_hooks(hooks, events.as_deref());
                continue;
            }
        };
        let Some(frame) = frame else {
            break;
        };
        let Ok(event) = frame else {
            record_partial_coverage(state, events.as_deref());
            continue;
        };
        if let Some(id) = event["session_id"].as_str() {
            state.session_id = Some(id.to_owned());
        }
        match event["type"].as_str() {
            Some("assistant") => record_assistant(&event, state, events.as_deref()),
            Some("user") => record_tool_results(&event, state, events.as_deref()),
            Some("control_request") => {
                if let Some(tx) = tx.as_ref() {
                    answer_control(event, tx, permissions.as_ref(), &mut pending);
                } else {
                    record_partial_coverage(state, events.as_deref());
                }
            }
            Some("result") => {
                state.is_error = event["is_error"].as_bool().unwrap_or(false)
                    || event["subtype"].as_str().is_some_and(|s| s != "success");
                state.result = Some(event["result"].as_str().unwrap_or_default().to_owned());
                pending.shutdown().await;
                tx.take();
            }
            _ => {}
        }
    }
    pending.shutdown().await;
    Ok(())
}

fn record_assistant(
    event: &Value,
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
) {
    let Some(blocks) = event["message"]["content"].as_array() else {
        return;
    };
    let parent_tool_call_id = parent_tool_call_id(event);
    let uuid = message_uuid(event);
    for block in blocks {
        match block["type"].as_str() {
            Some("text") => {
                if let Some(text) = block["text"].as_str().filter(|t| !t.trim().is_empty()) {
                    state.last_text = Some(truncate(text, MAX_RESULT_CHARS));
                }
            }
            Some("tool_use") => {
                let line = describe_tool_use(block);
                tracing::debug!(agent = "claude-code", "coding agent tool use");
                if state.activity.len() < MAX_ACTIVITY {
                    state.activity.push(line);
                }
                let Some(tool_call_id) = block["id"].as_str() else {
                    continue;
                };
                let name = block["name"].as_str().unwrap_or("tool");
                if state.tool_names.len() < 4096 && tool_call_id.len() <= 512 && name.len() <= 512 {
                    state
                        .tool_names
                        .insert(tool_call_id.to_owned(), name.to_owned());
                }
                let kind = if is_subagent_tool(name) {
                    CodingAgentEventKind::SubagentStarted
                } else {
                    CodingAgentEventKind::ToolStarted
                };
                if let Some(events) = events {
                    let source_id = source_id(uuid, tool_call_id, &kind);
                    events.record(CodingAgentEvent {
                        kind,
                        session_id: state.session_id.clone(),
                        tool_call_id: Some(tool_call_id.to_owned()),
                        parent_tool_call_id: parent_tool_call_id.clone(),
                        name: Some(name.to_owned()),
                        detail: tool_event_detail(block),
                        source_id,
                        ..CodingAgentEvent::default()
                    });
                }
            }
            _ => {}
        }
    }
}

fn record_tool_results(event: &Value, state: &RunState, events: Option<&dyn CodingAgentEventSink>) {
    let Some(events) = events else {
        return;
    };
    let Some(blocks) = event["message"]["content"].as_array() else {
        return;
    };
    let parent_tool_call_id = parent_tool_call_id(event);
    let uuid = message_uuid(event);
    for block in blocks {
        if block["type"] != "tool_result" {
            continue;
        }
        let Some(tool_call_id) = block["tool_use_id"].as_str() else {
            continue;
        };
        let name = state.tool_names.get(tool_call_id).cloned();
        let kind = if name.as_deref().is_some_and(is_subagent_tool) {
            CodingAgentEventKind::SubagentFinished
        } else {
            CodingAgentEventKind::ToolFinished
        };
        let source_id = source_id(uuid, tool_call_id, &kind);
        events.record(CodingAgentEvent {
            kind,
            session_id: state.session_id.clone(),
            tool_call_id: Some(tool_call_id.to_owned()),
            parent_tool_call_id: parent_tool_call_id.clone(),
            name,
            is_error: Some(block["is_error"].as_bool().unwrap_or(false)),
            detail: tool_result_detail(block),
            source_id,
        });
    }
}

fn record_partial_coverage(state: &RunState, events: Option<&dyn CodingAgentEventSink>) {
    if let Some(events) = events {
        events.record(CodingAgentEvent {
            kind: CodingAgentEventKind::Coverage,
            session_id: state.session_id.clone(),
            name: Some("stream-json".to_owned()),
            detail: Some("Malformed Claude Code stream JSON; event coverage is partial".to_owned()),
            ..CodingAgentEvent::default()
        });
    }
}

fn drain_hooks(hooks: &mut Option<HookSession>, events: Option<&dyn CodingAgentEventSink>) {
    if let (Some(hooks), Some(events)) = (hooks, events) {
        hooks.drain(events);
    }
}

fn is_subagent_tool(name: &str) -> bool {
    matches!(name, "Agent" | "Skill" | "Task")
}

fn parent_tool_call_id(event: &Value) -> Option<String> {
    event["parent_tool_use_id"]
        .as_str()
        .or_else(|| event["message"]["parent_tool_use_id"].as_str())
        .map(str::to_owned)
}

fn message_uuid(event: &Value) -> Option<&str> {
    event["uuid"]
        .as_str()
        .or_else(|| event["message"]["uuid"].as_str())
}

fn source_id(
    uuid: Option<&str>,
    tool_call_id: &str,
    kind: &CodingAgentEventKind,
) -> Option<String> {
    let kind = match kind {
        CodingAgentEventKind::ToolStarted => "tool_started",
        CodingAgentEventKind::ToolFinished => "tool_finished",
        CodingAgentEventKind::SubagentStarted => "subagent_started",
        CodingAgentEventKind::SubagentFinished => "subagent_finished",
        CodingAgentEventKind::WorkItem => "work_item",
        CodingAgentEventKind::Coverage => "coverage",
    };
    uuid.map(|uuid| format!("{uuid}:{tool_call_id}:{kind}"))
}

fn tool_event_detail(block: &Value) -> Option<String> {
    let input = &block["input"];
    let detail = [
        "command",
        "file_path",
        "pattern",
        "path",
        "description",
        "subject",
        "title",
    ]
    .iter()
    .find_map(|key| input[*key].as_str())?;
    Some(truncate(detail, MAX_EVENT_DETAIL_CHARS))
}

fn tool_result_detail(block: &Value) -> Option<String> {
    let content = &block["content"];
    let detail = if let Some(text) = content.as_str() {
        text.to_owned()
    } else if let Some(parts) = content.as_array() {
        parts
            .iter()
            .filter_map(|part| {
                part.as_str().or_else(|| {
                    (part["type"] == "text")
                        .then(|| part["text"].as_str())
                        .flatten()
                })
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        String::new()
    };
    (!detail.is_empty()).then(|| truncate(&detail, MAX_EVENT_DETAIL_CHARS))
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
    let cut = rushdino_common::text::truncate_chars(text, max_chars);
    if cut.len() == text.len() {
        return text.to_owned();
    }
    format!("{cut} …(truncated)")
}

/// Kills the agent and every process it started when the run ends or is aborted.
struct ProcessGroup(Option<u32>);

impl ProcessGroup {
    fn terminate(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.take().and_then(|pid| i32::try_from(pid).ok()) {
            // SAFETY: killpg only sends a signal; the group id is the child's pid.
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
        #[cfg(not(unix))]
        {
            self.0 = None;
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(test)]
#[path = "claude_code_tests.rs"]
mod tests;
