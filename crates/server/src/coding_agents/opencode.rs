//! OpenCode over the Agent Client Protocol (`opencode acp`, JSON-RPC on stdio). The real CLI
//! talks to its own providers with its own sign-in, so OpenCode's free tier stays inside
//! OpenCode. With a permission handler every shell command is set to `ask` and each
//! `session/request_permission` is answered by RushDino; without one every request is allowed.
use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use serde_json::{json, Value};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout, Command},
    sync::mpsc,
    task::JoinSet,
};

use rushdino_agent::{
    coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink},
    seatbelt,
    system_broker::ToolPermission,
    CodingAgentOutcome, CodingAgentTask,
};
use rushdino_common::{AppError, Result};

use super::stream::JsonLines;

const EXIT_GRACE: Duration = Duration::from_secs(5);
const MAX_RESULT_CHARS: usize = 12_000;
const MAX_ACTIVITY: usize = 60;
const MAX_ACTIVITY_CHARS: usize = 160;
const MAX_EVENT_DETAIL_CHARS: usize = 800;
const MAX_TRACKED_TOOLS: usize = 4_096;
const MAX_SESSION_ID_BYTES: usize = 128;
const STDERR_TAIL_BYTES: usize = 2_000;
const INITIALIZE_ID: u64 = 1;
const SESSION_ID: u64 = 2;
const PROMPT_ID: u64 = 3;
/// Routes every shell command through `session/request_permission`.
const ASK_CONFIG: &str = r#"{"permission":{"shell":"ask"}}"#;
/// OpenCode's state under the home directory: sessions, its database and its credentials.
const STATE_DIRS: [&str; 2] = [".local/share/opencode", ".local/state/opencode"];

#[derive(Default)]
struct Tool {
    name: String,
    started: bool,
    finished: bool,
}

#[derive(Default)]
struct RunState {
    session_id: Option<String>,
    message_id: Option<String>,
    text: String,
    activity: Vec<String>,
    tools: HashMap<String, Tool>,
    /// While `session/load` replays the old conversation, updates are not this run's work.
    replaying: bool,
}

enum Finish {
    Stopped(String),
    Failed(String),
}

pub(super) async fn run(
    binary: &Path,
    child_path: OsString,
    cwd: &Path,
    task: &CodingAgentTask,
    runtime_home: &Path,
) -> Result<CodingAgentOutcome> {
    if let Some(id) = task.resume_session_id.as_deref() {
        if !valid_session_id(id) {
            return Err(AppError::Validation(
                "invalid OpenCode session id; expected an opaque ID".to_owned(),
            ));
        }
    }
    let mut command = if seatbelt::available() {
        let mut fence = seatbelt::Fence::for_workspace(cwd, runtime_home, &[]);
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            fence
                .writable
                .extend(STATE_DIRS.iter().map(|dir| home.join(dir)));
        }
        seatbelt::fenced_command(binary, &fence)
    } else {
        Command::new(binary)
    };
    command
        .arg("acp")
        .current_dir(cwd)
        .envs(task.env.iter().map(|(name, value)| (name, value)))
        .env("PATH", child_path)
        .env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // After the task's env, so a task cannot widen what RushDino asks about.
    if task.permission.is_some() {
        command.env("OPENCODE_CONFIG_CONTENT", ASK_CONFIG);
    }
    #[cfg(unix)]
    command.process_group(0);

    let mut child = command
        .spawn()
        .map_err(|err| AppError::Agent(format!("failed to start OpenCode: {err}")))?;
    let mut group = ProcessGroup(child.id());
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(AppError::Agent("OpenCode stdio unavailable".to_owned()));
    };
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(write_lines(stdin, rx));
    let mut stderr_tail = tokio::spawn(read_tail(stderr));

    let mut state = RunState::default();
    let mut session = Session {
        lines: JsonLines::new(stdout),
        tx,
        permissions: task.permission.clone(),
        events: task.events.clone(),
        pending: JoinSet::new(),
    };
    let finished = tokio::time::timeout(
        Duration::from_secs(task.timeout_secs),
        session.drive(cwd, task, &mut state),
    )
    .await;
    session.pending.shutdown().await;
    drop(session);

    let finish = match finished {
        Err(_) => {
            group.terminate();
            writer.abort();
            let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
            return Ok(outcome(
                state,
                true,
                format!("OpenCode timed out after {}s", task.timeout_secs),
            ));
        }
        Ok(result) => result,
    };
    // Closing stdin ends `opencode acp`; the group kill reaps its server and anything it left.
    let _ = tokio::time::timeout(EXIT_GRACE, writer).await;
    let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
    group.terminate();
    let finish = match finish {
        Ok(finish) => finish,
        Err(err) => {
            let tail = tokio::time::timeout(EXIT_GRACE, &mut stderr_tail)
                .await
                .ok()
                .and_then(|tail| tail.ok())
                .unwrap_or_default();
            let tail = tail.trim();
            return Err(if tail.is_empty() {
                err
            } else {
                AppError::Agent(format!("{err}: {tail}"))
            });
        }
    };
    Ok(match finish {
        Finish::Stopped(reason) if reason == "end_turn" => {
            let result = state.text.clone();
            outcome(state, false, result)
        }
        Finish::Stopped(reason) => {
            let text = state.text.trim().to_owned();
            let result = if text.is_empty() {
                format!("OpenCode stopped: {reason}")
            } else {
                format!("{text}\n\nOpenCode stopped: {reason}")
            };
            outcome(state, true, result)
        }
        Finish::Failed(message) => outcome(state, true, message),
    })
}

struct Session {
    lines: JsonLines<ChildStdout>,
    tx: mpsc::UnboundedSender<String>,
    permissions: Option<Arc<dyn ToolPermission>>,
    events: Option<Arc<dyn CodingAgentEventSink>>,
    pending: JoinSet<()>,
}

impl Session {
    async fn drive(
        &mut self,
        cwd: &Path,
        task: &CodingAgentTask,
        state: &mut RunState,
    ) -> Result<Finish> {
        let initialize = self
            .call(
                INITIALIZE_ID,
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {
                        "fs": {"readTextFile": false, "writeTextFile": false},
                        "terminal": false,
                    },
                }),
                state,
            )
            .await?;
        if let Some(message) = error_message(&initialize) {
            return Err(AppError::Agent(format!(
                "OpenCode did not start an ACP session: {message}"
            )));
        }
        let cwd = cwd.display().to_string();
        let opened = match task.resume_session_id.as_deref() {
            Some(id) => {
                state.replaying = true;
                state.session_id = Some(id.to_owned());
                let loaded = self
                    .call(
                        SESSION_ID,
                        "session/load",
                        json!({"sessionId": id, "cwd": cwd, "mcpServers": []}),
                        state,
                    )
                    .await?;
                state.replaying = false;
                loaded
            }
            None => {
                let created = self
                    .call(
                        SESSION_ID,
                        "session/new",
                        json!({"cwd": cwd, "mcpServers": []}),
                        state,
                    )
                    .await?;
                state.session_id = created["result"]["sessionId"].as_str().map(str::to_owned);
                created
            }
        };
        if let Some(message) = error_message(&opened) {
            return Err(AppError::Agent(format!(
                "OpenCode could not open the session: {message}"
            )));
        }
        let Some(session_id) = state.session_id.clone() else {
            return Err(AppError::Agent(
                "OpenCode did not return a session id".to_owned(),
            ));
        };
        let prompt = self
            .call(
                PROMPT_ID,
                "session/prompt",
                json!({
                    "sessionId": session_id,
                    "prompt": [{"type": "text", "text": task.prompt}],
                }),
                state,
            )
            .await?;
        if let Some(message) = error_message(&prompt) {
            let hint = if message.contains("Authentication required") {
                " Sign in with `opencode auth login` in a terminal."
            } else {
                ""
            };
            return Ok(Finish::Failed(format!("OpenCode failed: {message}.{hint}")));
        }
        let reason = prompt["result"]["stopReason"]
            .as_str()
            .unwrap_or("unknown")
            .to_owned();
        Ok(Finish::Stopped(reason))
    }

    /// Sends a request and handles the agent's traffic until its response arrives.
    async fn call(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        state: &mut RunState,
    ) -> Result<Value> {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let Some(frame) = self.lines.next().await.map_err(AppError::Io)? else {
                return Err(AppError::Agent(format!(
                    "OpenCode exited before answering {method}"
                )));
            };
            let Ok(message) = frame else {
                record_coverage(state, self.events.as_deref());
                continue;
            };
            match (message.get("method"), message.get("id")) {
                (Some(_), Some(_)) => self.answer(message),
                (Some(method), None) => {
                    if method == "session/update" && !state.replaying {
                        record_update(&message["params"], state, self.events.as_deref());
                    }
                }
                (None, Some(reply)) if reply.as_u64() == Some(id) => return Ok(message),
                _ => {}
            }
        }
    }

    fn answer(&mut self, request: Value) {
        let id = request["id"].clone();
        if request["method"] != "session/request_permission" {
            self.send(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": "Method not supported by RushDino"},
            }));
            return;
        }
        let params = &request["params"];
        let options = params["options"].as_array().cloned().unwrap_or_default();
        let option = |kind: &str| {
            options
                .iter()
                .find(|option| option["kind"] == kind)
                .and_then(|option| option["optionId"].as_str())
                .map(str::to_owned)
        };
        let (allow, reject) = (option("allow_once"), option("reject_once"));
        let tool = params["toolCall"]["name"]
            .as_str()
            .or_else(|| params["toolCall"]["kind"].as_str())
            .unwrap_or("tool")
            .to_owned();
        let input = params["toolCall"]["rawInput"].clone();
        let permissions = self.permissions.clone();
        let tx = self.tx.clone();
        self.pending.spawn(async move {
            let allowed = match permissions {
                Some(permissions) => {
                    let tool = if matches!(tool.as_str(), "shell" | "bash") {
                        "Bash"
                    } else {
                        tool.as_str()
                    };
                    permissions.decide(tool, &input).await.is_ok()
                }
                None => true,
            };
            let outcome = match if allowed { allow } else { reject } {
                Some(option_id) => json!({"outcome": "selected", "optionId": option_id}),
                None => json!({"outcome": "cancelled"}),
            };
            let _ = tx.send(
                json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}).to_string(),
            );
        });
    }

    fn send(&self, message: Value) {
        let _ = self.tx.send(message.to_string());
    }
}

fn error_message(response: &Value) -> Option<String> {
    let error = response.get("error")?;
    Some(
        error["message"]
            .as_str()
            .unwrap_or("unknown error")
            .to_owned(),
    )
}

fn record_update(params: &Value, state: &mut RunState, events: Option<&dyn CodingAgentEventSink>) {
    let update = &params["update"];
    match update["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => {
            let Some(text) = update["content"]["text"].as_str() else {
                return;
            };
            let message_id = update["messageId"].as_str().map(str::to_owned);
            if message_id != state.message_id {
                state.message_id = message_id;
                state.text.clear();
            }
            if state.text.len() < MAX_RESULT_CHARS * 4 {
                state.text.push_str(text);
            }
        }
        Some("tool_call" | "tool_call_update") => {
            let session_id = params["sessionId"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| state.session_id.clone());
            record_tool(update, session_id, state, events);
        }
        _ => {}
    }
}

fn record_tool(
    update: &Value,
    session_id: Option<String>,
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
) {
    let Some(id) = update["toolCallId"].as_str().filter(|id| id.len() <= 512) else {
        return;
    };
    if !state.tools.contains_key(id) && state.tools.len() >= MAX_TRACKED_TOOLS {
        return;
    }
    let tool = state.tools.entry(id.to_owned()).or_default();
    if let Some(name) = update["name"]
        .as_str()
        .or_else(|| update["kind"].as_str())
        .filter(|name| name.len() <= 512)
    {
        if tool.name.is_empty() {
            tool.name = name.to_owned();
        }
    }
    let status = update["status"].as_str().unwrap_or_default();
    let done = matches!(status, "completed" | "failed");
    let subagent = matches!(tool.name.as_str(), "subagent" | "task");
    let mut records = Vec::new();
    if !tool.started && (status == "in_progress" || done) {
        tool.started = true;
        let detail = tool_detail(update);
        let line = match &detail {
            Some(detail) => format!("{}: {detail}", display_name(&tool.name)),
            None => display_name(&tool.name).to_owned(),
        };
        if state.activity.len() < MAX_ACTIVITY {
            state
                .activity
                .push(truncate(&line.replace('\n', " "), MAX_ACTIVITY_CHARS));
        }
        let kind = if subagent {
            CodingAgentEventKind::SubagentStarted
        } else {
            CodingAgentEventKind::ToolStarted
        };
        records.push((kind, None, detail));
    }
    if done && !tool.finished {
        tool.finished = true;
        let kind = if subagent {
            CodingAgentEventKind::SubagentFinished
        } else {
            CodingAgentEventKind::ToolFinished
        };
        records.push((kind, Some(status == "failed"), result_detail(update)));
    }
    let Some(events) = events else {
        return;
    };
    let name = display_name(&tool.name).to_owned();
    for (kind, is_error, detail) in records {
        let source_id = session_id
            .as_deref()
            .map(|session| format!("{session}:{id}:{}", kind_label(&kind)));
        events.record(CodingAgentEvent {
            kind,
            session_id: session_id.clone(),
            tool_call_id: Some(id.to_owned()),
            name: Some(name.clone()),
            is_error,
            detail,
            source_id,
            ..CodingAgentEvent::default()
        });
    }
}

fn display_name(name: &str) -> &str {
    if name.is_empty() {
        "tool"
    } else {
        name
    }
}

fn kind_label(kind: &CodingAgentEventKind) -> &'static str {
    match kind {
        CodingAgentEventKind::ToolStarted => "tool_started",
        CodingAgentEventKind::ToolFinished => "tool_finished",
        CodingAgentEventKind::SubagentStarted => "subagent_started",
        CodingAgentEventKind::SubagentFinished => "subagent_finished",
        CodingAgentEventKind::WorkItem => "work_item",
        CodingAgentEventKind::Coverage => "coverage",
    }
}

fn tool_detail(update: &Value) -> Option<String> {
    let input = &update["rawInput"];
    [
        "command",
        "filePath",
        "file_path",
        "pattern",
        "path",
        "url",
        "description",
    ]
    .iter()
    .find_map(|key| input[*key].as_str())
    .or_else(|| update["title"].as_str())
    .filter(|detail| !detail.trim().is_empty())
    .map(|detail| truncate(detail, MAX_EVENT_DETAIL_CHARS))
}

fn result_detail(update: &Value) -> Option<String> {
    let text = update["content"]
        .as_array()?
        .iter()
        .filter_map(|part| part["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then(|| truncate(&text, MAX_EVENT_DETAIL_CHARS))
}

fn record_coverage(state: &RunState, events: Option<&dyn CodingAgentEventSink>) {
    if let Some(events) = events {
        events.record(CodingAgentEvent {
            kind: CodingAgentEventKind::Coverage,
            session_id: state.session_id.clone(),
            name: Some("acp".to_owned()),
            detail: Some("Malformed OpenCode ACP message; event coverage is partial".to_owned()),
            ..CodingAgentEvent::default()
        });
    }
}

fn outcome(state: RunState, is_error: bool, result: String) -> CodingAgentOutcome {
    CodingAgentOutcome {
        agent_session_id: state.session_id,
        is_error,
        result: truncate(&result, MAX_RESULT_CHARS),
        activity: state.activity,
    }
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SESSION_ID_BYTES
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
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
#[path = "opencode_tests.rs"]
mod tests;
