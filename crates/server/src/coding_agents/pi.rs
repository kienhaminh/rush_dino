//! Pi RPC-mode adapter. Tool permissions are bridged through an explicit extension UI request.
use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use rushdino_agent::{
    coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink},
    seatbelt,
    system_broker::ToolPermission,
    CodingAgentOutcome, CodingAgentTask,
};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, Command},
    sync::mpsc,
    task::{JoinHandle, JoinSet},
};

use super::stream::JsonLines;

const EXIT_GRACE: Duration = Duration::from_secs(10);
const MAX_RPC_RECORD_BYTES: usize = 1024 * 1024;
const MAX_RESULT_CHARS: usize = 12_000;
const MAX_ACTIVITY: usize = 60;
const MAX_ACTIVITY_CHARS: usize = 160;
const MAX_EVENTS: usize = 512;
const STDERR_TAIL_BYTES: usize = 2_000;
const TOOL_PERMISSION_TITLE: &str = "RushDino tool permission";
const TOOL_PERMISSION_PREFIX: &str = "RUSHDINO_TOOL_PERMISSION:";
const MAX_PERMISSION_PAYLOAD_BYTES: usize = 256_000;
const STATE_REQUEST_ID: &str = "rushdino-state";
const OBSERVER_REQUEST_ID: &str = "rushdino-observer";
const PROMPT_REQUEST_ID: &str = "rushdino-prompt";
const OBSERVER_READY_COMMAND: &str = "rushdino-permission-bridge-ready";
const PI_TOOLS: &str = "read,bash,edit,write,grep,find,ls";
const MAX_SESSION_SCAN_ENTRIES: usize = 4_096;
const MAX_SESSION_SCAN_DEPTH: usize = 4;
const MAX_SESSION_HEADER_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct RunState {
    session_id: Option<String>,
    last_text: Option<String>,
    is_error: bool,
    settled: bool,
    prompt_accepted: bool,
    activity: Vec<String>,
    tool_names: HashMap<String, String>,
    events_recorded: usize,
    events_truncated: bool,
    progress_coverage_recorded: bool,
}

pub(super) async fn run(
    binary: &Path,
    child_path: OsString,
    cwd: &Path,
    task: &CodingAgentTask,
    runtime_home: &Path,
) -> Result<CodingAgentOutcome> {
    let resume_id = task.resume_session_id.as_deref();
    if let Some(id) = resume_id {
        if !valid_session_id(id) {
            return Err(AppError::Validation(
                "invalid Pi session id; expected an opaque ID, not a path".to_owned(),
            ));
        }
        if task.session_id.is_none() {
            return Err(AppError::Validation(
                "cannot resume a Pi session without a RushDino session scope".to_owned(),
            ));
        }
    }

    let session_dir = task
        .session_id
        .as_deref()
        .map(|scope| prepare_session_directory(runtime_home, scope))
        .transpose()?;
    if let (Some(id), Some(session_dir)) = (resume_id, session_dir.as_ref()) {
        if !session_file_exists(session_dir, id, cwd)? {
            return Err(AppError::Validation(
                "Pi session id was not found in this RushDino session".to_owned(),
            ));
        }
    }
    // Pi may persist rotated OAuth credentials. Keep its state directory fixed to the standard
    // user location and grant the sandbox access to auth.json alone, including atomic-write
    // siblings with that filename prefix.
    let pi_agent_dir = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .map(|home| home.join(".pi").join("agent"))
        .ok_or_else(|| AppError::Validation("could not locate the Pi user directory".to_owned()))?;
    let pi_auth_file = pi_agent_dir.join("auth.json");
    let observer = task
        .permission
        .as_ref()
        .map(|_| ObserverFile::create())
        .transpose()?;
    let observer_path = observer
        .as_ref()
        .map(|observer| {
            observer.path().to_str().map(str::to_owned).ok_or_else(|| {
                AppError::Validation("Pi observer path is not valid UTF-8".to_owned())
            })
        })
        .transpose()?;

    let mut command = if seatbelt::available() {
        let mut fence = seatbelt::Fence::for_workspace(cwd, runtime_home, &[]);
        if let Some(session_dir) = &session_dir {
            fence.writable.push(session_dir.clone());
        }
        fence.writable.push(pi_auth_file.clone());
        fence.prefixes.push(pi_auth_file);
        seatbelt::fenced_command(binary, &fence)
    } else {
        Command::new(binary)
    };
    command.args([
        "--mode",
        "rpc",
        "--tools",
        PI_TOOLS,
        "--no-extensions",
        "--no-skills",
        "--no-prompt-templates",
        "--no-themes",
        "--no-mcp",
        "--no-approve",
    ]);
    if let Some(observer_path) = &observer_path {
        command.args(["--extension", observer_path]);
    }
    if let Some(session_dir) = &session_dir {
        command.args([
            "--session-dir",
            session_dir.to_str().ok_or_else(|| {
                AppError::Validation("Pi session directory is not valid UTF-8".to_owned())
            })?,
        ]);
        if let Some(id) = resume_id {
            // --session-id only accepts an ID. Unlike --session, it cannot load an arbitrary path.
            command.args(["--session-id", id]);
        }
    } else {
        command.arg("--no-session");
    }
    command
        .current_dir(cwd)
        .envs(task.env.iter().map(|(name, value)| (name, value)))
        .env("PATH", child_path)
        .env("PI_CODING_AGENT_DIR", &pi_agent_dir)
        .env("PI_OFFLINE", "1")
        .env("PI_SKIP_VERSION_CHECK", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);

    let mut child = command
        .spawn()
        .map_err(|err| AppError::Agent(format!("failed to start Pi: {err}")))?;
    let mut group = ProcessGroup(child.id());
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(AppError::Agent("Pi RPC stdio unavailable".to_owned()));
    };

    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let mut writer = tokio::spawn(write_records(stdin, rx));
    let mut stderr_tail = tokio::spawn(read_tail(stderr));
    let mut state = RunState::default();
    let finished = tokio::time::timeout(
        Duration::from_secs(task.timeout_secs.max(1)),
        read_events(stdout, &tx, task, observer_path.is_some(), &mut state),
    )
    .await;
    drop(tx);

    match finished {
        Err(_) => {
            stop_group(&mut group, &mut child, &mut writer).await;
            let _ = tokio::time::timeout(EXIT_GRACE, &mut stderr_tail).await;
            return Ok(outcome(
                state,
                true,
                format!("Pi timed out after {}s", task.timeout_secs.max(1)),
            ));
        }
        Ok(Err(err)) => {
            stop_group(&mut group, &mut child, &mut writer).await;
            let tail = tokio::time::timeout(EXIT_GRACE, &mut stderr_tail)
                .await
                .ok()
                .and_then(|tail| tail.ok())
                .unwrap_or_default();
            if tail.trim().is_empty() {
                return Err(err);
            }
            return Err(AppError::Agent(format!("{err}: {}", tail.trim())));
        }
        Ok(Ok(())) => {}
    }

    match tokio::time::timeout(EXIT_GRACE, &mut writer).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(err))) => {
            group.terminate();
            let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
            return Err(AppError::Agent(format!(
                "Pi RPC input writer failed: {err}"
            )));
        }
        Ok(Err(err)) => {
            group.terminate();
            let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
            return Err(AppError::Agent(format!(
                "Pi RPC input writer failed: {err}"
            )));
        }
        Err(_) => {
            stop_group(&mut group, &mut child, &mut writer).await;
            return Ok(outcome(
                state,
                true,
                "Pi did not finish closing its RPC input".to_owned(),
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
            let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
            return Ok(outcome(
                state,
                true,
                "Pi did not exit after agent_settled".to_owned(),
            ));
        }
    };
    group.terminate();
    let tail = tokio::time::timeout(EXIT_GRACE, &mut stderr_tail)
        .await
        .ok()
        .and_then(|tail| tail.ok())
        .unwrap_or_default();

    let result = state.last_text.clone().unwrap_or_default();
    if !status.success() {
        let detail = if tail.trim().is_empty() {
            format!("Pi exited with {status}")
        } else {
            format!("Pi exited with {status}: {}", tail.trim())
        };
        return Ok(outcome(state, true, detail));
    }
    let is_error = state.is_error;
    let result = if result.trim().is_empty() && is_error {
        "Pi run was aborted".to_owned()
    } else {
        result
    };
    Ok(outcome(state, is_error, result))
}

async fn stop_group(
    group: &mut ProcessGroup,
    child: &mut Child,
    writer: &mut JoinHandle<std::io::Result<()>>,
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
    tx: &mpsc::UnboundedSender<String>,
    task: &CodingAgentTask,
    observer_required: bool,
    state: &mut RunState,
) -> Result<()> {
    let permissions = &task.permission;
    let events = &task.events;
    let resume_id = task.resume_session_id.as_deref();
    let prompt = task.prompt.as_str();
    let mut records = JsonLines::new(stdout);
    let mut pending = JoinSet::new();
    let mut state_response_seen = false;
    let mut observer_requested = false;
    let mut prompt_sent = false;
    send_record(tx, json!({"type":"get_state", "id":STATE_REQUEST_ID}))?;

    loop {
        let record = records
            .next()
            .await
            .map_err(|err| AppError::Agent(format!("Pi RPC stream read failed: {err}")))?;
        let Some(record) = record else {
            return Err(AppError::Agent("Pi exited before agent_settled".to_owned()));
        };
        let event = record.map_err(|()| {
            AppError::Agent("Pi RPC emitted malformed or oversized JSONL".to_owned())
        })?;

        match event["type"].as_str() {
            Some("response") => {
                if event["id"] == STATE_REQUEST_ID {
                    if state_response_seen {
                        return Err(AppError::Agent(
                            "Pi returned get_state more than once".to_owned(),
                        ));
                    }
                    state_response_seen = true;
                    if event["success"] != true {
                        return Err(AppError::Agent("Pi rejected get_state".to_owned()));
                    }
                    let session_id = event["data"]["sessionId"]
                        .as_str()
                        .filter(|id| valid_session_id(id))
                        .ok_or_else(|| {
                            AppError::Agent("Pi returned an invalid session id".to_owned())
                        })?
                        .to_owned();
                    if resume_id.is_some_and(|expected| expected != session_id) {
                        return Err(AppError::Agent(
                            "Pi opened a different session than requested".to_owned(),
                        ));
                    }
                    state.session_id = Some(session_id);
                    record_coverage(
                        state,
                        events.as_deref(),
                        "pi:coverage:rpc",
                        "Pi RPC exposes tool lifecycle events, but no reliable work-item graph.",
                    );
                    if observer_required {
                        observer_requested = true;
                        send_record(tx, json!({"type":"get_commands", "id":OBSERVER_REQUEST_ID}))?;
                    } else {
                        send_prompt(tx, prompt)?;
                        prompt_sent = true;
                    }
                }
                if event["id"] == OBSERVER_REQUEST_ID {
                    if !observer_requested {
                        return Err(AppError::Agent(
                            "Pi returned an unexpected observer readiness response".to_owned(),
                        ));
                    }
                    let observer_ready = event["success"] == true
                        && event["data"]["commands"]
                            .as_array()
                            .is_some_and(|commands| {
                                commands.iter().any(|command| {
                                    command["name"] == OBSERVER_READY_COMMAND
                                        && command["source"] == "extension"
                                })
                            });
                    if !observer_ready {
                        return Err(AppError::Agent(
                            "Pi permission observer did not load; refusing to run tools".to_owned(),
                        ));
                    }
                    if !prompt_sent {
                        send_prompt(tx, prompt)?;
                        prompt_sent = true;
                    }
                }
                if event["id"] == PROMPT_REQUEST_ID {
                    if !prompt_sent {
                        return Err(AppError::Agent(
                            "Pi acknowledged a prompt before the permission observer was ready"
                                .to_owned(),
                        ));
                    }
                    if event["success"] != true {
                        return Err(AppError::Agent("Pi rejected the prompt command".to_owned()));
                    }
                    match event["data"]["disposition"].as_str() {
                        Some("started" | "queued") => state.prompt_accepted = true,
                        Some("handled") => {
                            return Err(AppError::Agent(
                                "Pi handled the prompt without starting an agent run".to_owned(),
                            ));
                        }
                        _ => {
                            return Err(AppError::Agent(
                                "Pi returned an unknown prompt disposition".to_owned(),
                            ));
                        }
                    }
                }
            }
            Some("extension_ui_request") => {
                answer_extension_ui(
                    event,
                    tx,
                    permissions.as_ref(),
                    &mut pending,
                    state,
                    events.as_deref(),
                );
            }
            Some("tool_execution_start") => {
                record_tool_start(&event, state, events.as_deref());
            }
            Some("tool_execution_update") => {
                if !state.progress_coverage_recorded {
                    state.progress_coverage_recorded = true;
                    record_coverage(
                        state,
                        events.as_deref(),
                        "pi:progress",
                        "Pi reported partial tool progress; progress updates are not retained.",
                    );
                }
            }
            Some("tool_execution_end") => {
                record_tool_finish(&event, state, events.as_deref());
            }
            Some("message_end") => record_message_end(&event, state),
            Some("auto_retry_start" | "retry_start") => {
                push_activity(state, "Pi is retrying a model request".to_owned());
            }
            Some("compaction_start") => {
                push_activity(state, "Pi is compacting the session context".to_owned());
            }
            Some("compaction_end") if event["errorMessage"].is_string() => {
                push_activity(state, "Pi context compaction failed".to_owned());
            }
            Some("extension_error") => {
                if observer_required {
                    return Err(AppError::Agent(
                        "Pi permission observer reported an error; refusing to continue".to_owned(),
                    ));
                }
                record_coverage(
                    state,
                    events.as_deref(),
                    "pi:coverage:extension-error",
                    "Pi reported an extension error; work observation may be incomplete.",
                );
            }
            Some("agent_settled") => {
                state.settled = true;
                state.is_error |= event["aborted"].as_bool().unwrap_or(false);
                if !state.prompt_accepted {
                    // A fast run may settle before its prompt response arrives. Keep reading so
                    // the correlated response can confirm that this prompt actually started.
                    continue;
                }
                pending.shutdown().await;
                return Ok(());
            }
            _ => {}
        }
        if state.settled && state.prompt_accepted {
            pending.shutdown().await;
            return Ok(());
        }
    }
}

fn answer_extension_ui(
    event: Value,
    tx: &mpsc::UnboundedSender<String>,
    permissions: Option<&Arc<dyn ToolPermission>>,
    pending: &mut JoinSet<()>,
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
) {
    let method = event["method"].as_str().unwrap_or_default();
    if matches!(
        method,
        "notify" | "setStatus" | "setWidget" | "setTitle" | "set_editor_text"
    ) {
        return;
    }
    let request_id = event["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let Some(request_id) = request_id else {
        record_coverage(
            state,
            events,
            "pi:coverage:ui-missing-id",
            "Pi extension dialog had no request id and could not be answered.",
        );
        return;
    };

    let parsed = (method == "confirm"
        && event["title"] == TOOL_PERMISSION_TITLE
        && event["message"]
            .as_str()
            .is_some_and(|message| message.len() <= MAX_RPC_RECORD_BYTES))
    .then(|| event["message"].as_str().and_then(parse_permission_payload))
    .flatten();

    let Some((tool, input)) = parsed.filter(|(tool, _)| allowed_tool(tool)) else {
        if method == "confirm" && event["title"] == TOOL_PERMISSION_TITLE {
            record_coverage(
                state,
                events,
                &format!("pi:permission:invalid:{request_id}"),
                "Malformed or unsupported Pi permission request was denied.",
            );
        }
        let _ = send_record(
            tx,
            json!({
                "type":"extension_ui_response", "id":request_id, "cancelled":true
            }),
        );
        return;
    };
    let Some(permissions) = permissions else {
        let _ = send_record(
            tx,
            json!({
                "type":"extension_ui_response", "id":request_id, "confirmed":false
            }),
        );
        return;
    };

    let permissions = permissions.clone();
    let tx = tx.clone();
    pending.spawn(async move {
        let permission_tool = if tool == "bash" {
            "Bash"
        } else {
            tool.as_str()
        };
        let allowed = permissions.decide(permission_tool, &input).await.is_ok();
        let response = json!({
            "type":"extension_ui_response", "id":request_id, "confirmed":allowed
        });
        let _ = send_record(&tx, response);
    });
}

fn parse_permission_payload(message: &str) -> Option<(String, Value)> {
    let data = message.strip_prefix(TOOL_PERMISSION_PREFIX)?;
    if data.len() > MAX_PERMISSION_PAYLOAD_BYTES {
        return None;
    }
    let payload: Value = serde_json::from_str(data).ok()?;
    let tool = payload["toolName"].as_str()?.to_owned();
    let input = payload.get("input")?.clone();
    input.is_object().then_some((tool, input))
}

fn allowed_tool(tool: &str) -> bool {
    matches!(
        tool,
        "read" | "bash" | "edit" | "write" | "grep" | "find" | "ls"
    )
}

fn record_tool_start(
    event: &Value,
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
) {
    let Some(name) = event["toolName"].as_str() else {
        record_coverage(
            state,
            events,
            "pi:coverage:tool-start-name",
            "Pi tool start event did not include a tool name.",
        );
        return;
    };
    let Some(id) = event["toolCallId"].as_str().filter(|id| !id.is_empty()) else {
        record_coverage(
            state,
            events,
            &format!("pi:coverage:tool-start:{name}"),
            "Pi tool start event did not include a tool call id.",
        );
        return;
    };
    if state.tool_names.len() < MAX_EVENTS / 2 {
        state.tool_names.insert(id.to_owned(), name.to_owned());
    }
    push_activity(
        state,
        truncate(&name.replace('\n', " "), MAX_ACTIVITY_CHARS),
    );
    record_tool_event(
        state,
        events,
        CodingAgentEvent {
            kind: CodingAgentEventKind::ToolStarted,
            tool_call_id: Some(id.to_owned()),
            parent_tool_call_id: event["parentToolCallId"].as_str().map(str::to_owned),
            name: Some(name.to_owned()),
            ..Default::default()
        },
    );
}

fn record_tool_finish(
    event: &Value,
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
) {
    let Some(id) = event["toolCallId"].as_str().filter(|id| !id.is_empty()) else {
        record_coverage(
            state,
            events,
            "pi:coverage:tool-end-id",
            "Pi tool finish event did not include a tool call id.",
        );
        return;
    };
    let name = event["toolName"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| state.tool_names.get(id).cloned());
    let is_error = event["isError"].as_bool();
    record_tool_event(
        state,
        events,
        CodingAgentEvent {
            kind: CodingAgentEventKind::ToolFinished,
            tool_call_id: Some(id.to_owned()),
            parent_tool_call_id: event["parentToolCallId"].as_str().map(str::to_owned),
            name,
            is_error,
            ..Default::default()
        },
    );
}

fn record_tool_event(
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
    mut event: CodingAgentEvent,
) {
    event.source_id = event.tool_call_id.as_deref().map(|id| {
        format!(
            "{}:{}:{}",
            state.session_id.as_deref().unwrap_or("unknown-session"),
            id,
            match event.kind {
                CodingAgentEventKind::ToolStarted => "start",
                CodingAgentEventKind::ToolFinished => "finish",
                _ => "other",
            }
        )
    });
    event.session_id = state.session_id.clone();
    record_event(state, events, event);
}

fn record_coverage(
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
    source_id: &str,
    detail: &str,
) {
    record_event(
        state,
        events,
        CodingAgentEvent {
            kind: CodingAgentEventKind::Coverage,
            session_id: state.session_id.clone(),
            source_id: Some(source_id.to_owned()),
            name: Some("Pi RPC".to_owned()),
            detail: Some(detail.to_owned()),
            ..CodingAgentEvent::default()
        },
    );
}

fn record_event(
    state: &mut RunState,
    events: Option<&dyn CodingAgentEventSink>,
    event: CodingAgentEvent,
) {
    let Some(events) = events else {
        return;
    };
    if state.events_recorded < MAX_EVENTS {
        events.record(event);
        state.events_recorded += 1;
        return;
    }
    if !state.events_truncated {
        events.record(CodingAgentEvent {
            kind: CodingAgentEventKind::Coverage,
            session_id: state.session_id.clone(),
            source_id: Some("pi:coverage:events-truncated".to_owned()),
            name: Some("Pi RPC".to_owned()),
            detail: Some(
                "Pi event output exceeded the adapter limit; coverage is partial.".to_owned(),
            ),
            ..CodingAgentEvent::default()
        });
        state.events_truncated = true;
    }
}

fn record_message_end(event: &Value, state: &mut RunState) {
    if event["message"]["role"] != "assistant" {
        return;
    }
    if event["message"]["stopReason"] == "error" {
        state.is_error = true;
    }
    let Some(content) = event["message"]["content"].as_array() else {
        return;
    };
    let text = content
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("");
    if !text.trim().is_empty() {
        state.last_text = Some(truncate(&text, MAX_RESULT_CHARS));
    }
}

fn push_activity(state: &mut RunState, line: String) {
    if state.activity.len() < MAX_ACTIVITY {
        state
            .activity
            .push(truncate(&line.replace('\n', " "), MAX_ACTIVITY_CHARS));
    }
}

fn send_record(tx: &mpsc::UnboundedSender<String>, record: Value) -> Result<()> {
    let line = serde_json::to_string(&record)
        .map_err(|err| AppError::Agent(format!("could not encode Pi RPC command: {err}")))?;
    if line.len() > MAX_RPC_RECORD_BYTES {
        return Err(AppError::Validation(
            "Pi RPC command exceeds the protocol record limit".to_owned(),
        ));
    }
    tx.send(line)
        .map_err(|_| AppError::Agent("Pi RPC input closed unexpectedly".to_owned()))
}

fn send_prompt(tx: &mpsc::UnboundedSender<String>, prompt: &str) -> Result<()> {
    send_record(
        tx,
        json!({"type":"prompt", "id":PROMPT_REQUEST_ID, "message":prompt}),
    )
}

async fn write_records(
    mut stdin: ChildStdin,
    mut rx: mpsc::UnboundedReceiver<String>,
) -> std::io::Result<()> {
    while let Some(line) = rx.recv().await {
        stdin.write_all(line.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await?;
    }
    Ok(())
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

fn prepare_session_directory(app_home: &Path, scope: &str) -> Result<PathBuf> {
    if scope.is_empty() || scope.len() > 96 {
        return Err(AppError::Validation(
            "invalid RushDino session scope for Pi storage".to_owned(),
        ));
    }
    let home = app_home.canonicalize().map_err(|err| {
        AppError::Agent(format!(
            "cannot locate RushDino home for Pi sessions: {err}"
        ))
    })?;
    let encoded_scope = hex::encode(scope.as_bytes());
    let mut path = home.clone();
    for component in ["coding_agents", "pi", &encoded_scope, "sessions"] {
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => {
                return Err(AppError::Validation(
                    "Pi session storage path is not a directory".to_owned(),
                ));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(&path) {
                Ok(()) => {}
                Err(create_err) if create_err.kind() == std::io::ErrorKind::AlreadyExists => {
                    let metadata = fs::symlink_metadata(&path)?;
                    if !metadata.file_type().is_dir() {
                        return Err(AppError::Validation(
                            "Pi session storage path is not a directory".to_owned(),
                        ));
                    }
                }
                Err(create_err) => return Err(AppError::Io(create_err)),
            },
            Err(err) => return Err(AppError::Io(err)),
        }
        set_private_directory(&path)?;
    }
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(&home) {
        return Err(AppError::Validation(
            "Pi session storage escaped RushDino home".to_owned(),
        ));
    }
    Ok(canonical)
}

fn session_file_exists(root: &Path, id: &str, cwd: &Path) -> Result<bool> {
    let cwd = cwd.canonicalize().map_err(AppError::Io)?;
    let cwd = cwd
        .to_str()
        .ok_or_else(|| AppError::Validation("Pi project path is not valid UTF-8".to_owned()))?;
    let suffix = format!("_{id}.jsonl");
    let bare_name = format!("{id}.jsonl");
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    let mut scanned = 0usize;

    while let Some((directory, depth)) = pending.pop() {
        for entry in fs::read_dir(directory)? {
            scanned += 1;
            if scanned > MAX_SESSION_SCAN_ENTRIES {
                return Ok(false);
            }
            let entry = entry?;
            let file_type = entry.file_type()?;
            let path = entry.path();
            if file_type.is_dir() {
                if depth < MAX_SESSION_SCAN_DEPTH {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if (name.ends_with(&suffix) || name == bare_name)
                && session_header_matches(&path, id, cwd)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn session_header_matches(path: &Path, id: &str, cwd: &str) -> Result<bool> {
    let file = fs::File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::with_capacity(256);
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let content_len = newline.unwrap_or(available.len());
        if line.len() + content_len > MAX_SESSION_HEADER_BYTES {
            return Ok(false);
        }
        line.extend_from_slice(&available[..content_len]);
        let consumed = content_len + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            break;
        }
    }
    let Ok(header) = serde_json::from_slice::<Value>(&line) else {
        return Ok(false);
    };
    Ok(header["type"] == "session" && header["id"] == id && header["cwd"] == cwd)
}

#[cfg(unix)]
fn set_private_directory(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(AppError::Io)
}

#[cfg(not(unix))]
fn set_private_directory(_path: &Path) -> Result<()> {
    Ok(())
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

struct ObserverFile {
    directory: PathBuf,
    path: PathBuf,
}

impl ObserverFile {
    fn create() -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let temp = std::env::temp_dir();
        for _ in 0..8 {
            let directory = temp.join(format!(
                "rushdino-pi-observer-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&directory) {
                Ok(()) => {
                    if let Err(err) = set_private_directory(&directory) {
                        let _ = fs::remove_dir_all(&directory);
                        return Err(err);
                    }
                    let path = directory.join("observer.ts");
                    if let Err(err) = fs::write(&path, include_str!("pi_observer.ts")) {
                        let _ = fs::remove_dir_all(&directory);
                        return Err(AppError::Io(err));
                    }
                    if let Err(err) = set_private_file(&path) {
                        let _ = fs::remove_dir_all(&directory);
                        return Err(err);
                    }
                    return Ok(Self { directory, path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(AppError::Io(err)),
            }
        }
        Err(AppError::Agent(
            "could not create a private Pi observer file".to_owned(),
        ))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ObserverFile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[cfg(unix)]
fn set_private_file(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(AppError::Io)
}

#[cfg(not(unix))]
fn set_private_file(_path: &Path) -> Result<()> {
    Ok(())
}

fn truncate(text: &str, max_chars: usize) -> String {
    let cut = rushdino_common::text::truncate_chars(text, max_chars);
    if cut.len() == text.len() {
        return text.to_owned();
    }
    format!("{cut} …(truncated)")
}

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
#[path = "pi_tests.rs"]
mod tests;
