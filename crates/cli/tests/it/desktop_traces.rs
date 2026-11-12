//! H16: nested command executions and their evidence as the desktop sees
//! them (A09, A21). Production `build_app_with_state`, real migrations and
//! listeners, the real `rushdino-supervisor`, actual Seatbelt domains, HMAC
//! and task credentials, the desktop WebSocket and a recorded LLM at the
//! HTTP seam. Evidence goes to `$CARGO_TARGET_TMPDIR/desktop_traces/`.
//!
//! Failure modes this guards:
//! - a script that catches a failed child and returns a success-looking
//!   value hides the child from the operator, or its evidence (receipt,
//!   exit, stderr, artifact, the file effect a sibling applied) is
//!   unreachable without raw JSON;
//! - execution events are written only where a handler remembers to, so a
//!   recovery, stop, reconciliation or script-call path leaves a gap;
//! - reading from a cursor repeats or skips a step, across pages or across
//!   a server restart; cursors are not strictly increasing;
//! - execution history lives only in the lossy span buffer, so dropped or
//!   purged diagnostic spans erase receipts, unknown outcomes or
//!   reconciliation history;
//! - command, script and process spans are unjoinable to the run's trace,
//!   or lack the task's project, conversation and Epoch attribution;
//! - a stop request, cleanup in progress, confirmed stop and unconfirmed
//!   cleanup collapse into one "cancelled", or an unknown execution looks
//!   settled before an operator reconciles it;
//! - another task's credential reads a task's events, trace or artifacts,
//!   or the operator route accepts a mismatched task/artifact pair;
//! - events, spans, detail views or WebSocket frames carry credentials,
//!   argv secrets or task tokens; output bounds and truncation flags are
//!   lost in the desktop view;
//! - Activity does not link a command task run to its executions;
//! - a verified task's lifecycle (verifying, awaiting agent, succeeded) and
//!   its verifications are missing from the feed, a failed attempt vanishes
//!   once a later one passes, a check is not bound to its execution, or
//!   verification and check spans are unjoinable to the verify command;
//! - verification events or spans carry check argv, env or criterion text.
use crate::support;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{Json, Router, extract::State, routing::post};
use futures::StreamExt;
use rushdino_common::AppConfig;
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use support::{
    Evidence, Http, IsolatedServer, PROVIDER_KEY, assert_error, free_port, head_commit,
    process::{
        Task, admit, admit_checks, call, configure, create_project, developer_dir, launch, rid,
        scrub, settle, sh, sha, supervisor_binary, verification_settled, wait_run,
    },
    start_isolated_server,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const SECRET: &str = "h16-operator-secret-5c2d";
const CHECK_CANARY: &str = "h16-check-canary-7e1a";

/// Writes a file, runs a failing check, reads a missing file and stores an
/// evidence artifact, then reports success anyway.
const A09_JS: &str = r#"
const TERMINAL = ["succeeded", "failed", "expired", "cancelled", "unknown"];
const settle = async (id) => {
  let cursor = 0;
  for (;;) {
    const w = await rd.call("execution.wait", {executionId: id, cursor, timeoutMs: 10000});
    if (w.status === "failed" || TERMINAL.includes(w.data.state)) return w;
    cursor = w.data.cursor;
  }
};
const wrote = await rd.call("files.write", {workspaceId: input.workspaceId, path: "out/a09.txt", content: "partial", createOnly: true});
const run = await rd.call("exec.process", {workspaceId: input.workspaceId, argv: ["/bin/sh", "-c", input.shell], timeoutMs: 30000, mode: "oneshot"});
const done = await settle(run.executionId);
let missing;
try {
  missing = await rd.call("files.read", {workspaceId: input.workspaceId, path: "missing.txt"});
} catch (e) {
  missing = {status: "threw"};
}
const note = await rd.call("artifact.put", {content: "exit " + done.data.exit.code, encoding: "utf8", mimeType: "text/plain", displayName: "a09 evidence"});
return {ok: true, wrote: wrote.status, check: done.data.state, missing: missing.status, note: note.data.artifactId};
"#;

const CHECKS: &str = "A09 a script that catches a failed child and returns success still shows the failed child, its receipt, stderr and exit in the operator detail view\n\
A09 the script span stays ok but carries failedChildren; the failed process span and its command span are errors under it\n\
A09 a sibling's recorded file effect is its own event and stays on its result, with path and digest\n\
A21 events read from cursor 0 in pages, again after a restart and resumed from a middle cursor are strictly increasing, unique and complete against the authoritative rows\n\
A21 another task's credential cannot read the task's events, trace or artifacts; the operator route refuses a mismatched task pair\n\
A21 command, script and process spans join the run's trace with project, conversation and Epoch attribution; events carry the same trace and span IDs\n\
addendum stop requested and cleanup in progress are recorded before a confirmed stop; a corrupt journal leaves unknown with unconfirmed cleanup until an operator reconciles\n\
addendum purging a trace's span rows leaves events, receipts, detail and reconciliation history intact; the one-slot span buffer run records its drop count\n\
addendum events, spans, detail views and WebSocket frames carry no credentials, argv secrets or task tokens; output bounds survive\n\
addendum a verified task's transitions running, verifying, awaiting_agent, verifying, succeeded are task.state events with the stored version\n\
addendum each verification is started, check and finished events bound to its invocation, check execution, evidence and receipt digest; the failed attempt stays\n\
addendum verification spans sit under the execution.verify command span, carry outcome and check results, and parent their check process spans; no check definition leaks\n\
activity a command task run lists its task and execution counts\n";

#[derive(Clone, Default)]
struct Llm {
    requests: Arc<Mutex<Vec<Value>>>,
}

fn objective_of(content: &str) -> &str {
    content
        .lines()
        .find_map(|line| line.strip_prefix("Objective: "))
        .unwrap_or(content)
}

/// The objective is a JSON list of `{"tool", "arguments"}` calls made in
/// order; anything else answers in plain text.
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    llm.requests.lock().unwrap().push(body);
    let user = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let objective = objective_of(messages[user]["content"].as_str().unwrap_or_default());
    let done = messages[user..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .count();
    let calls: Vec<Value> = serde_json::from_str(objective).unwrap_or_default();
    let usage = json!({"prompt_tokens": 40, "completion_tokens": 2, "total_tokens": 42});
    let chunk = match calls.get(done) {
        Some(call) => json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": call["tool"], "arguments": call["arguments"].to_string()},
        }]}, "finish_reason": "tool_calls"}], "usage": usage}),
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}], "usage": usage})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// The tool results the model saw last for `objective`.
fn tool_results(llm: &Llm, objective: &str) -> Vec<String> {
    let requests = llm.requests.lock().unwrap();
    let last = requests
        .iter()
        .filter(|body| {
            body["messages"].as_array().is_some_and(|all| {
                all.iter()
                    .rev()
                    .find(|m| m["role"] == "user")
                    .is_some_and(|m| {
                        m["role"] == "user"
                            && m["content"]
                                .as_str()
                                .is_some_and(|c| objective_of(c) == objective)
                    })
            })
        })
        .max_by_key(|body| body["messages"].as_array().map_or(0, Vec::len))
        .unwrap_or_else(|| panic!("no llm request for {objective}"));
    let messages = last["messages"].as_array().unwrap();
    let start = messages
        .iter()
        .rposition(|message| message["role"] == "user")
        .unwrap();
    messages[start..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// Every event of `task` after `cursor`, in pages of `limit`.
async fn events_after(http: &Http, task: &str, cursor: i64, limit: u32) -> Vec<Value> {
    let mut cursor = cursor;
    let mut out = Vec::new();
    loop {
        let (status, page) = http
            .get(&format!(
                "/api/commands/v1/tasks/{task}/events?cursor={cursor}&limit={limit}"
            ))
            .await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["taskId"], task, "{page}");
        let events = page["events"].as_array().expect("events").clone();
        assert!(events.len() <= limit as usize, "page bounded: {page}");
        let next = page["nextCursor"].as_i64().expect("nextCursor");
        if events.is_empty() {
            assert_eq!(next, cursor, "an empty page keeps the cursor: {page}");
            assert_eq!(page["hasMore"], false, "{page}");
            return out;
        }
        assert_eq!(
            next,
            events.last().unwrap()["cursor"].as_i64().unwrap(),
            "{page}"
        );
        out.extend(events);
        cursor = next;
    }
}

fn cursors(events: &[Value]) -> Vec<i64> {
    events
        .iter()
        .map(|e| e["cursor"].as_i64().unwrap())
        .collect()
}

fn strictly_increasing(events: &[Value]) {
    let seen = cursors(events);
    assert!(
        seen.windows(2).all(|w| w[0] < w[1]),
        "cursors not strictly increasing: {seen:?}"
    );
}

fn of_kind<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["kind"] == kind).collect()
}

fn states_of<'a>(events: &'a [Value], execution: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e["kind"] == "execution.state" && e["executionId"] == execution)
        .collect()
}

/// Every lifecycle version an execution has had appears exactly once.
async fn versions_complete(db: &SqlitePool, events: &[Value], execution: &str) {
    let version: i64 = sqlx::query_scalar("SELECT version FROM command_executions WHERE id = ?")
        .bind(execution)
        .fetch_one(db)
        .await
        .unwrap();
    let seen: BTreeSet<i64> = states_of(events, execution)
        .iter()
        .map(|e| e["detail"]["version"].as_i64().unwrap())
        .collect();
    let expected: BTreeSet<i64> = (1..=version).collect();
    assert_eq!(seen, expected, "missing lifecycle versions of {execution}");
}

/// One `command.started` and one `command.result` per recorded invocation.
async fn invocations_complete(db: &SqlitePool, events: &[Value], task: &str) -> usize {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT invocation_id, state FROM command_invocations WHERE task_id = ? ORDER BY created_at",
    )
    .bind(task)
    .fetch_all(db)
    .await
    .unwrap();
    for (invocation, state) in &rows {
        let started = events
            .iter()
            .filter(|e| e["kind"] == "command.started" && e["invocationId"] == invocation.as_str())
            .count();
        let results = events
            .iter()
            .filter(|e| e["kind"] == "command.result" && e["invocationId"] == invocation.as_str())
            .count();
        assert_eq!(started, 1, "started events for {invocation}");
        assert_eq!(
            results,
            usize::from(state == "settled"),
            "result events for {invocation}"
        );
    }
    rows.len()
}

fn authorization(method: &str, path: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(now, &nonce, method, path, b""),
    );
    format!("HMAC-SHA256 {now}.{nonce}.{signature}")
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn desktop_socket(port: u16) -> Socket {
    let mut request = format!("ws://127.0.0.1:{port}/api/ws/chat")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        authorization("GET", "/api/ws/chat").parse().unwrap(),
    );
    connect_async(request).await.expect("connect websocket").0
}

/// `command_event` frames for `task` until one reaches `cursor`.
async fn frames_until(socket: &mut Socket, task: &str, cursor: i64) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut frames = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let message = tokio::time::timeout(left, socket.next())
            .await
            .unwrap_or_else(|_| panic!("no command_event frame for {task} at {cursor}: {frames:?}"))
            .expect("socket open")
            .expect("frame");
        let Message::Text(text) = message else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).unwrap_or_default();
        if frame["type"] == "command_event" && frame["task_id"] == task {
            let reached = frame["cursor"].as_i64().unwrap() >= cursor;
            frames.push(frame);
            if reached {
                return frames;
            }
        }
    }
}

async fn run_trace(db: &SqlitePool, run: &str) -> String {
    sqlx::query_scalar("SELECT trace_id FROM runtime_runs WHERE id = ?")
        .bind(run)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn task_epoch(db: &SqlitePool, task: &str) -> Option<String> {
    sqlx::query_scalar("SELECT epoch_id FROM command_tasks WHERE id = ?")
        .bind(task)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn execution_state(db: &SqlitePool, id: &str) -> Value {
    let text: String = sqlx::query_scalar(
        "SELECT json_object('state', state, 'version', version, 'cleanup', cleanup, \
         'outcome', outcome, 'stopReason', stop_reason) FROM command_executions WHERE id = ?",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

async fn settled_state(db: &SqlitePool, id: &str) -> Value {
    let started = Instant::now();
    loop {
        let row = execution_state(db, id).await;
        if ["succeeded", "failed", "expired", "cancelled", "unknown"]
            .contains(&row["state"].as_str().unwrap())
        {
            return row;
        }
        assert!(
            started.elapsed() < Duration::from_secs(40),
            "{id} never settled: {row}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn sv_home(home: &Path, task: &str) -> PathBuf {
    home.join("sv").join(&sha(task.as_bytes())[..16])
}

/// The PID of the Supervisor serving `task`, by its home in `ps`.
fn sv_pid(home: &Path, task: &str) -> Option<i32> {
    let needle = sv_home(home, task).display().to_string();
    let out = std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,args="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.contains("rushdino-supervisor") && l.contains(" serve ") && l.contains(&needle))
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
}

extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, signal: i32) -> i32;
}

/// SIGKILLs the Supervisor serving `task`, as a combined server and
/// Supervisor loss.
async fn kill_supervisor(home: &Path, task: &str) -> i32 {
    let pid = sv_pid(home, task).expect("a Supervisor serves the task");
    // SAFETY: SIGKILL to a Supervisor this test found by its home.
    unsafe { libc_kill(pid, 9) };
    let started = Instant::now();
    // SAFETY: signal 0 only checks existence.
    while unsafe { libc_kill(pid, 0) } == 0 {
        assert!(started.elapsed() < Duration::from_secs(5), "{pid} survived");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    pid
}

/// The corrupt-journal writer stays alive until its fixture releases it.
struct TickWriter {
    gate: PathBuf,
    stopped: PathBuf,
    tick: PathBuf,
}

impl TickWriter {
    fn stop(&self) -> std::io::Result<()> {
        match std::fs::remove_file(&self.gate) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let started = Instant::now();
        while self.tick.exists() && !self.stopped.exists() {
            if started.elapsed() >= Duration::from_secs(5) {
                return Err(std::io::Error::other("fixture writer did not stop"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

impl Drop for TickWriter {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            if std::thread::panicking() {
                eprintln!("fixture writer cleanup failed: {error}");
            } else {
                panic!("fixture writer cleanup failed: {error}");
            }
        }
    }
}

fn lines(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

async fn until_growing(path: &Path) {
    let started = Instant::now();
    loop {
        let before = lines(path);
        tokio::time::sleep(Duration::from_millis(300)).await;
        if lines(path) > before && before > 0 {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{} never grew",
            path.display()
        );
    }
}

async fn restart(home: &Path, edit: impl FnOnce(&mut AppConfig)) -> IsolatedServer {
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    edit(&mut config);
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    start_isolated_server(home, config).await
}

/// Span rows of `trace` by span ID.
async fn spans(db: &SqlitePool, trace: &str) -> BTreeMap<String, Value> {
    sqlx::query_scalar::<_, String>(
        "SELECT json_object('spanId', span_id, 'parentSpanId', parent_span_id, 'kind', kind, \
         'name', name, 'status', status, 'failureClass', failure_class, 'projectId', project_id, \
         'conversationId', conversation_id, 'epochId', epoch_id, 'retentionPin', retention_pin, \
         'attributes', json(attributes_json), 'endedAt', ended_at) \
         FROM trace_spans WHERE trace_id = ?",
    )
    .bind(trace)
    .fetch_all(db)
    .await
    .unwrap()
    .into_iter()
    .map(|text| {
        let span: Value = serde_json::from_str(&text).unwrap();
        (span["spanId"].as_str().unwrap().to_owned(), span)
    })
    .collect()
}

fn leaks(text: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    if text.contains(PROVIDER_KEY) {
        found.push("provider key");
    }
    if text.contains(SECRET) {
        found.push("operator secret");
    }
    if text.contains("rdtask_") {
        found.push("task token");
    }
    if text.contains(CHECK_CANARY) {
        found.push("check definition");
    }
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)]
async fn desktop_inspects_nested_executions_and_their_evidence() {
    let mut ev = Evidence::default();
    let llm = Llm::default();
    let llm_base = support::serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(recorded_llm)))
            .with_state(llm.clone()),
    )
    .await;
    let root_dir = tempfile::tempdir().expect("root");
    let root = root_dir.path().canonicalize().unwrap();
    let home = root.join(".rushdino");
    let project = root.join("project");
    std::fs::create_dir_all(project.join("out")).unwrap();
    let project = project.canonicalize().unwrap();
    let helper = supervisor_binary();
    let helper_sha = sha(&std::fs::read(&helper).unwrap());
    let macos = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let port = free_port();
    let read_roots: Vec<PathBuf> = if macos { vec![developer_dir()] } else { vec![] };
    let config = configure(&home, port, &llm_base, SECRET, true, &helper, read_roots);
    let mut server = start_isolated_server(&home, config).await;
    let http = Http::new(port, Some(SECRET));
    let db = SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("observe db");
    let (alpha, ws) = create_project(&http, "alpha", &project).await;
    let beta_dir = root.join("beta");
    std::fs::create_dir_all(&beta_dir).unwrap();
    let (beta, _) = create_project(&http, "beta", &beta_dir).await;
    let other = admit(&http, &beta, "idle").await;
    wait_run(&http, &other.run).await;
    let mut frames_seen: Vec<Value> = Vec::new();

    if !macos {
        server.stop().await;
        support::write_evidence(
            "desktop_traces",
            &json!({
                "scenario": "H16 desktop execution traces (A09, A21)",
                "commit": head_commit(),
                "os": std::env::consts::OS,
                "result": "sandbox_unavailable on an unsupported host",
            }),
            &ev.events,
            "cargo test -p rushdino-cli --test it desktop_traces::\n",
            &[],
        );
        return;
    }
    let mut socket = desktop_socket(port).await;

    // --- A09 through the agent: one tool call, a failed child caught by the script.
    std::fs::write(project.join("canary.txt"), format!("key={PROVIDER_KEY}\n"))
        .expect("controlled output-redaction canary");
    let shell = "cat canary.txt; echo boom >&2; exit 3";
    let objective = json!([crate::support::process::catalog_tool(
        "exec.script",
        "agent-a09",
        json!({"source": A09_JS, "input": {"workspaceId": ws, "shell": shell}})
    ),])
    .to_string();
    let a09 = admit(&http, &alpha, &objective).await;
    assert_eq!(wait_run(&http, &a09.run).await["state"], "completed");
    let accepted = crate::support::process::catalog_tool_result(&tool_results(&llm, &objective)[0]);
    assert_eq!(accepted["status"], "accepted", "{accepted}");
    let script_id = accepted["executionId"].as_str().unwrap().to_owned();
    let done = settle(&a09.http(port), &script_id).await;
    ev.record("A09.settled", "http", done.clone());
    let outcome = &done["data"]["script"];
    assert_eq!(done["data"]["state"], "succeeded", "{done}");
    assert_eq!(outcome["value"]["ok"], true, "{done}");
    assert_eq!(outcome["value"]["check"], "failed", "{done}");
    assert_eq!(outcome["failedChildren"], 2, "{done}");
    let note_id = outcome["value"]["note"].as_str().unwrap().to_owned();
    let child = outcome["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["commandId"] == "exec.process")
        .expect("process child")
        .clone();
    let child_id = child["executionId"].as_str().unwrap().to_owned();
    let read_child = outcome["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["commandId"] == "files.read")
        .expect("files.read child")
        .clone();
    assert_eq!(read_child["status"], "failed", "{read_child}");
    assert_eq!(outcome["value"]["wrote"], "succeeded", "{done}");
    let write_invocation = outcome["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["commandId"] == "files.write")
        .expect("files.write child")["invocationId"]
        .as_str()
        .unwrap()
        .to_owned();

    // Events: every step from cursor 0 in small pages, joined to the tree.
    let a09_events = events_after(&http, &a09.id, 0, 7).await;
    ev.record(
        "A21.a09-events",
        "http",
        json!({"count": a09_events.len(), "cursors": cursors(&a09_events)}),
    );
    strictly_increasing(&a09_events);
    let invocations = invocations_complete(&db, &a09_events, &a09.id).await;
    assert!(invocations >= 6, "{invocations}");
    versions_complete(&db, &a09_events, &script_id).await;
    versions_complete(&db, &a09_events, &child_id).await;
    let child_states = states_of(&a09_events, &child_id);
    assert!(
        child_states
            .iter()
            .all(|e| e["parentExecutionId"] == script_id.as_str()),
        "{child_states:?}"
    );
    let last_child = child_states.last().unwrap();
    assert_eq!(last_child["state"], "failed", "{last_child}");
    assert_eq!(last_child["detail"]["exitCode"], 3, "{last_child}");
    assert_eq!(
        states_of(&a09_events, &script_id).last().unwrap()["state"],
        "succeeded"
    );
    let calls: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM command_script_calls WHERE execution_id = ?")
            .bind(&script_id)
            .fetch_one(&db)
            .await
            .unwrap();
    let script_calls = of_kind(&a09_events, "script.call");
    assert_eq!(
        script_calls.len() as i64,
        calls * 2,
        "pending + settled per call"
    );
    assert!(
        script_calls
            .iter()
            .all(|e| e["parentExecutionId"] == script_id.as_str())
    );
    let failed_read = script_calls
        .iter()
        .find(|e| e["commandId"] == "files.read" && e["state"] == "failed")
        .expect("failed files.read call event");
    assert_eq!(failed_read["detail"]["errorCode"], read_child["errorCode"]);
    let effect = of_kind(&a09_events, "command.effect")
        .into_iter()
        .find(|e| e["invocationId"] == write_invocation.as_str())
        .expect("the file effect is an event");
    assert_eq!(effect["parentExecutionId"], script_id.as_str(), "{effect}");
    assert_eq!(effect["detail"]["effect"]["kind"], "file_write", "{effect}");
    assert_eq!(
        effect["detail"]["effect"]["path"], "out/a09.txt",
        "{effect}"
    );
    assert_eq!(
        effect["detail"]["effect"]["newDigest"],
        sha(b"partial"),
        "{effect}"
    );
    let write_result = of_kind(&a09_events, "command.result")
        .into_iter()
        .find(|e| e["invocationId"] == write_invocation.as_str())
        .expect("files.write result");
    assert_eq!(write_result["detail"]["effect"]["path"], "out/a09.txt");
    let note_event = of_kind(&a09_events, "artifact.available")
        .into_iter()
        .find(|e| e["detail"]["artifactId"] == note_id.as_str())
        .expect("artifact event");
    assert_eq!(note_event["parentExecutionId"], script_id.as_str());
    assert!(note_event["detail"]["sha256"].is_string(), "{note_event}");

    // Trace: joinable to the run, with attribution; the script span shows
    // its failed children though it succeeded.
    let trace = run_trace(&db, &a09.run).await;
    let tree = spans(&db, &trace).await;
    let epoch = task_epoch(&db, &a09.id).await;
    assert!(epoch.is_some(), "the task is pinned to an Epoch");
    let script_span = tree.get(&script_id).expect("script span").clone();
    let child_span = tree.get(&child_id).expect("process span").clone();
    ev.record(
        "A09.spans",
        "db",
        json!({"script": script_span, "child": child_span}),
    );
    assert_eq!(script_span["kind"], "script");
    assert_eq!(script_span["status"], "ok");
    assert_eq!(
        script_span["attributes"]["failedChildren"], 2,
        "{script_span}"
    );
    let script_command = tree
        .get(script_span["parentSpanId"].as_str().expect("script parent"))
        .expect("exec.script command span");
    assert_eq!(script_command["kind"], "command");
    assert_eq!(script_command["name"], "exec.script");
    let agent_parent = tree
        .get(
            script_command["parentSpanId"]
                .as_str()
                .expect("command parent"),
        )
        .expect("the run's request span");
    assert_eq!(agent_parent["kind"], "request");
    assert_eq!(child_span["kind"], "process");
    assert_eq!(child_span["status"], "error");
    assert_eq!(child_span["failureClass"], "tool_error");
    let child_command = tree
        .get(child_span["parentSpanId"].as_str().unwrap())
        .expect("exec.process command span");
    assert_eq!(child_command["name"], "exec.process");
    assert_eq!(child_command["parentSpanId"], script_id.as_str());
    for span in [&script_span, &child_span, script_command, child_command] {
        assert_eq!(span["projectId"], alpha.as_str(), "{span}");
        assert_eq!(span["conversationId"], "desktop", "{span}");
        assert_eq!(span["epochId"], json!(epoch), "{span}");
    }
    for event in &a09_events {
        assert_eq!(event["traceId"], trace.as_str(), "{event}");
        let span = event["spanId"].as_str().expect("span id");
        assert!(
            tree.contains_key(span),
            "event span {span} not in the trace"
        );
    }
    let (status, trace_view) = http.get(&format!("/api/traces/{trace}")).await;
    assert_eq!(status, 200, "{trace_view}");

    // Operator detail: failure evidence without raw terminal work.
    let (status, detail) = http
        .get(&format!(
            "/api/commands/v1/tasks/{}/executions/{script_id}",
            a09.id
        ))
        .await;
    ev.record("A09.detail-script", "http", detail.clone());
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["execution"]["state"], "succeeded");
    assert_eq!(detail["execution"]["script"]["failedChildren"], 2);
    assert_eq!(detail["trace"]["traceId"], trace.as_str());
    assert_eq!(detail["trace"]["spanId"], script_id.as_str());
    let (status, child_detail) = http
        .get(&format!(
            "/api/commands/v1/tasks/{}/executions/{child_id}?maxBytes=64",
            a09.id
        ))
        .await;
    ev.record("A09.detail-child", "http", child_detail.clone());
    assert_eq!(status, 200, "{child_detail}");
    let child_view = &child_detail["execution"];
    assert_eq!(child_view["state"], "failed");
    assert_eq!(child_view["exit"]["code"], 3);
    assert_eq!(child_detail["parentExecutionId"], script_id.as_str());
    assert!(
        child_view["output"]["stderr"]["content"]
            .as_str()
            .unwrap()
            .contains("boom")
    );
    let stdout = child_view["output"]["stdout"]["content"].as_str().unwrap();
    assert!(!stdout.contains(PROVIDER_KEY), "{stdout}");
    assert!(stdout.contains("key="), "{stdout}");
    let (status, bounded) = http
        .get(&format!(
            "/api/commands/v1/tasks/{}/executions/{child_id}?maxBytes=4",
            a09.id
        ))
        .await;
    assert_eq!(status, 200, "{bounded}");
    let page = &bounded["execution"]["output"]["stdout"];
    assert_eq!(page["content"].as_str().unwrap().len(), 4, "{page}");
    assert_eq!(page["nextOffset"], 4, "{page}");
    assert!(page["sizeBytes"].as_u64().unwrap() > 4, "{page}");
    let (status, note) = http
        .get(&format!(
            "/api/commands/v1/tasks/{}/artifacts/{note_id}",
            a09.id
        ))
        .await;
    ev.record("A09.artifact", "http", note.clone());
    assert_eq!(status, 200, "{note}");
    assert_eq!(note["content"], "exit 3", "{note}");
    assert_eq!(note["artifact"]["artifactId"], note_id.as_str());

    // --- A21: cross-task access is denied at every seam.
    let oh = other.http(port);
    let (status, cross) = call(&oh, "artifact.get", &rid(), json!({"artifactId": note_id})).await;
    ev.record(
        "A21.cross-artifact",
        "http",
        json!({"status": status, "body": cross}),
    );
    assert_eq!(status, 404, "{cross}");
    assert_error(&cross, "not_found");
    let (status, cross) = oh
        .get(&format!("/api/commands/v1/tasks/{}/events", a09.id))
        .await;
    ev.record(
        "A21.cross-events",
        "http",
        json!({"status": status, "body": cross}),
    );
    assert_eq!(status, 403, "{cross}");
    assert_error(&cross, "capability_denied");
    let (status, cross) = oh
        .get(&format!("/api/commands/v1/tasks/{}/events", other.id))
        .await;
    assert_eq!(
        status, 403,
        "a task reads no event feed, even its own: {cross}"
    );
    let (status, cross) = oh.get(&format!("/api/traces/{trace}")).await;
    ev.record(
        "A21.cross-trace",
        "http",
        json!({"status": status, "body": cross}),
    );
    assert_eq!(status, 403, "{cross}");
    for path in [
        format!("/api/commands/v1/tasks/{}/artifacts/{note_id}", other.id),
        format!("/api/commands/v1/tasks/{}/executions/{script_id}", other.id),
    ] {
        let (status, mismatched) = http.get(&path).await;
        ev.record(
            "A21.mismatched-pair",
            "http",
            json!({"path": path, "status": status, "body": mismatched}),
        );
        assert_eq!(status, 404, "{mismatched}");
        assert_error(&mismatched, "not_found");
    }
    let (status, unauthenticated) = Http::new(port, None)
        .get(&format!("/api/commands/v1/tasks/{}/events", a09.id))
        .await;
    assert_eq!(status, 401, "{unauthenticated}");

    // --- Activity links the run to its task and execution counts.
    let (status, detail) = http.get(&format!("/api/projects/{alpha}")).await;
    assert_eq!(status, 200, "{detail}");
    let entry = detail["activity"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == a09.run.as_str())
        .expect("activity row")
        .clone();
    ev.record("activity.a09", "http", entry.clone());
    assert_eq!(entry["taskId"], a09.id.as_str(), "{entry}");
    assert_eq!(entry["traceId"], trace.as_str(), "{entry}");
    assert_eq!(entry["executions"]["total"], 2, "{entry}");
    assert_eq!(entry["executions"]["failed"], 1, "{entry}");
    assert_eq!(entry["executions"]["unknown"], 0, "{entry}");

    // --- A verified task: lifecycle states and verifications in the feed and the trace.
    std::fs::write(project.join("h16-state.txt"), "draft\n").unwrap();
    let ready = json!({
        "id": "ready",
        "criterion": format!("the state file says ready {CHECK_CANARY}"),
        "evaluator": "deterministic",
        "workspaceId": ws,
        "argv": sh(&format!("grep -qx ready h16-state.txt # {CHECK_CANARY}")),
        "env": {"H16_CANARY": CHECK_CANARY},
        "timeoutMs": 30_000,
    });
    let (status, admitted) = admit_checks(&http, &alpha, json!([ready]), None).await;
    assert_eq!(status, 202, "{admitted}");
    let verified = Task {
        id: admitted["data"]["taskId"].as_str().unwrap().to_owned(),
        run: admitted["data"]["runId"].as_str().unwrap().to_owned(),
        token: admitted["data"]["credential"]["token"]
            .as_str()
            .unwrap()
            .to_owned(),
    };
    assert_eq!(wait_run(&http, &verified.run).await["state"], "completed");
    let vh = verified.http(port);
    let mut attempts = Vec::new();
    for content in [None, Some("ready\n")] {
        if let Some(content) = content {
            let (status, read) = call(
                &vh,
                "files.read",
                &rid(),
                json!({"workspaceId": ws, "path": "h16-state.txt"}),
            )
            .await;
            assert_eq!(status, 200, "{read}");
            let (status, wrote) = call(
                &vh,
                "files.write",
                &rid(),
                json!({"workspaceId": ws, "path": "h16-state.txt", "content": content,
                       "expectedDigest": read["data"]["digest"]}),
            )
            .await;
            assert_eq!(status, 200, "{wrote}");
        }
        let version = task_version(&vh, &verified.id).await;
        let (status, started) = call(
            &vh,
            "execution.verify",
            &rid(),
            json!({"executionId": verified.id, "expectedVersion": version}),
        )
        .await;
        assert_eq!(status, 202, "{started}");
        let settled = verification_settled(&vh, &verified.id).await;
        ev.record("verified.settled", "http", settled["verification"].clone());
        attempts.push(settled);
    }
    assert_eq!(attempts[0]["state"], "awaiting_agent", "{}", attempts[0]);
    assert_eq!(attempts[0]["verification"]["outcome"], "checks_failed");
    assert_eq!(attempts[1]["state"], "succeeded", "{}", attempts[1]);
    assert_eq!(attempts[1]["verification"]["outcome"], "verified");
    let verifications: Vec<Value> = attempts.iter().map(|a| a["verification"].clone()).collect();

    let verified_events = events_after(&http, &verified.id, 0, 5).await;
    strictly_increasing(&verified_events);
    invocations_complete(&db, &verified_events, &verified.id).await;
    let task_states: Vec<(&str, &str)> = of_kind(&verified_events, "task.state")
        .iter()
        .map(|e| {
            (
                e["detail"]["priorState"].as_str().unwrap(),
                e["state"].as_str().unwrap(),
            )
        })
        .collect();
    ev.record(
        "verified.task-states",
        "http",
        json!({"transitions": task_states, "cursors": cursors(&verified_events)}),
    );
    assert_eq!(
        task_states,
        [
            ("running", "verifying"),
            ("verifying", "awaiting_agent"),
            ("awaiting_agent", "verifying"),
            ("verifying", "succeeded"),
        ]
    );
    let final_version: i64 = sqlx::query_scalar("SELECT version FROM command_tasks WHERE id = ?")
        .bind(&verified.id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        of_kind(&verified_events, "task.state").last().unwrap()["detail"]["version"],
        final_version
    );
    let vtrace = run_trace(&db, &verified.run).await;
    let vtree = spans(&db, &vtrace).await;
    let vepoch = task_epoch(&db, &verified.id).await;
    let cursor_of = |e: &Value| e["cursor"].as_i64().unwrap();
    for verification in &verifications {
        let id = verification["verificationId"].as_str().unwrap();
        let own = |kind: &str| -> Vec<&Value> {
            of_kind(&verified_events, kind)
                .into_iter()
                .filter(|e| e["detail"]["verificationId"] == id)
                .collect()
        };
        let (started, checks, finished) = (
            own("verification.started"),
            own("verification.check"),
            own("verification.finished"),
        );
        assert_eq!(started.len(), 1, "{started:?}");
        assert_eq!(finished.len(), 1, "{finished:?}");
        let (started, finished) = (started[0], finished[0]);
        assert_eq!(started["invocationId"], verification["invocationId"]);
        assert_eq!(started["requestId"], verification["requestId"]);
        assert_eq!(
            started["detail"]["checksSha256"],
            verification["checksSha256"]
        );
        assert_eq!(finished["state"], verification["state"], "{finished}");
        assert_eq!(finished["detail"]["outcome"], verification["outcome"]);
        assert_eq!(finished["detail"]["taskState"], verification["taskState"]);
        assert_eq!(
            finished["detail"]["receiptSha256"], verification["receiptSha256"],
            "{finished}"
        );
        assert_eq!(
            checks
                .iter()
                .map(|e| e["state"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["running", "running", check_result(verification)],
            "{checks:?}"
        );
        let bound = checks.last().unwrap();
        let execution = verification["checks"][0]["executionId"].as_str().unwrap();
        assert_eq!(bound["executionId"], execution, "{bound}");
        assert_eq!(bound["detail"]["checkId"], "ready");
        assert_eq!(
            bound["detail"]["exitCode"],
            verification["checks"][0]["exitCode"]
        );
        assert_eq!(
            bound["detail"]["evidenceArtifactId"],
            verification["checks"][0]["evidenceArtifactId"]
        );
        assert!(
            checks
                .iter()
                .all(|c| cursor_of(started) < cursor_of(c) && cursor_of(c) < cursor_of(finished))
        );
        versions_complete(&db, &verified_events, execution).await;

        let span = vtree.get(id).expect("verification span").clone();
        ev.record("verified.span", "db", span.clone());
        assert_eq!(span["kind"], "verification", "{span}");
        let passed = verification["state"] == "passed";
        assert_eq!(
            span["status"],
            if passed { "ok" } else { "error" },
            "{span}"
        );
        assert_eq!(
            span["attributes"]["outcome"], verification["outcome"],
            "{span}"
        );
        assert_eq!(
            span["attributes"]["checks"]["ready"],
            check_result(verification),
            "{span}"
        );
        assert!(span["endedAt"].is_string(), "{span}");
        let command = vtree
            .get(span["parentSpanId"].as_str().expect("verification parent"))
            .expect("execution.verify command span");
        assert_eq!(command["kind"], "command");
        assert_eq!(command["name"], "execution.verify");
        let process = vtree.get(execution).expect("check process span");
        assert_eq!(process["kind"], "process", "{process}");
        assert_eq!(process["parentSpanId"], id, "{process}");
        for span in [&span, command, process] {
            assert_eq!(span["projectId"], alpha.as_str(), "{span}");
            assert_eq!(span["conversationId"], "desktop", "{span}");
            assert_eq!(span["epochId"], json!(vepoch), "{span}");
        }
    }
    for event in &verified_events {
        assert_eq!(event["traceId"], vtrace.as_str(), "{event}");
        if event["kind"] != "task.state" {
            let span = event["spanId"].as_str().expect("span id");
            assert!(
                vtree.contains_key(span),
                "event span {span} not in the trace"
            );
        }
    }
    let tail = verified_events.last().unwrap()["cursor"].as_i64().unwrap();
    frames_seen.extend(frames_until(&mut socket, &verified.id, tail).await);

    // --- Stop visibility: requested and cleaning up before confirmed stopped.
    let stop = admit(&http, &alpha, "idle").await;
    wait_run(&http, &stop.run).await;
    let sh = stop.http(port);
    let (status, started) = launch(
        &sh,
        &rid(),
        json!({"workspaceId": ws, "mode": "oneshot", "timeoutMs": 600000,
               "argv": ["/bin/sh", "-c", "trap '' TERM; while :; do echo t; sleep 0.1; done"]}),
    )
    .await;
    assert_eq!(status, 202, "{started}");
    let held = started["executionId"].as_str().unwrap().to_owned();
    let (status, cancelled) = call(
        &sh,
        "execution.cancel",
        &rid(),
        json!({"executionId": held, "reason": "operator stop"}),
    )
    .await;
    assert!(status == 200 || status == 202, "{cancelled}");
    let stopped = settle(&sh, &held).await;
    ev.record("stop.settled", "http", stopped.clone());
    assert_eq!(stopped["data"]["state"], "cancelled", "{stopped}");
    assert_eq!(stopped["data"]["cleanup"], "confirmed_stopped", "{stopped}");
    let stop_events = events_after(&http, &stop.id, 0, 100).await;
    strictly_increasing(&stop_events);
    versions_complete(&db, &stop_events, &held).await;
    let held_states = states_of(&stop_events, &held);
    let requested = held_states
        .iter()
        .position(|e| {
            e["detail"]["stopRequestedAt"].is_string() && e["detail"]["cleanup"] == "stopping"
        })
        .expect("a stop requested / cleaning up step");
    let confirmed = held_states
        .iter()
        .position(|e| e["detail"]["cleanup"] == "confirmed_stopped")
        .expect("a confirmed stop step");
    assert!(requested < confirmed, "{held_states:?}");
    assert_eq!(held_states[confirmed]["state"], "cancelled");
    assert!(
        held_states[..confirmed]
            .iter()
            .all(|e| e["state"] != "cancelled"),
        "cancelled shown before a confirmed stop"
    );
    assert_eq!(held_states[confirmed]["detail"]["stopReason"], "cancel");
    let last_stop_cursor = stop_events.last().unwrap()["cursor"].as_i64().unwrap();
    frames_seen.extend(frames_until(&mut socket, &stop.id, last_stop_cursor).await);

    // --- Unknown: a corrupt journal across a restart; no replay, only reconciliation.
    let unknown = admit(&http, &alpha, "idle").await;
    wait_run(&http, &unknown.run).await;
    let tick = project.join("out/h16-tick.txt");
    let writer = TickWriter {
        gate: project.join("out/h16-running"),
        stopped: project.join("out/h16-stopped"),
        tick: tick.clone(),
    };
    std::fs::write(&writer.gate, "").expect("writer gate");
    let (status, started) = launch(
        &unknown.http(port),
        &rid(),
        json!({"workspaceId": ws, "mode": "oneshot", "timeoutMs": 600000,
               "argv": ["/bin/sh", "-c", "trap '' TERM HUP; while [ -f out/h16-running ]; do echo x >> out/h16-tick.txt; sleep 0.1; done; echo stopped > out/h16-stopped"]}),
    )
    .await;
    assert_eq!(status, 202, "{started}");
    let lost = started["executionId"].as_str().unwrap().to_owned();
    until_growing(&tick).await;

    let before_restart = events_after(&http, &stop.id, 0, 3).await;
    let a09_before = a09_events.clone();
    let middle = before_restart[before_restart.len() / 2]["cursor"]
        .as_i64()
        .unwrap();
    server.stop().await;
    let killed = kill_supervisor(&home, &unknown.id).await;
    ev.record(
        "unknown.supervisor-killed",
        "process",
        json!({"pid": killed}),
    );
    until_growing(&tick).await;
    let journal = sv_home(&home, &unknown.id).join("journal.jsonl");
    let mut bytes = std::fs::read(&journal).unwrap();
    let at = bytes.iter().position(|b| *b == b'"').unwrap() + 3;
    bytes[at] ^= 0x01;
    std::fs::write(&journal, bytes).unwrap();
    server = restart(&home, |config| config.tracing.channel_capacity = 1).await;
    let mut socket = desktop_socket(port).await;

    let lost_row = settled_state(&db, &lost).await;
    ev.record("unknown.settled", "db", lost_row.clone());
    assert_eq!(lost_row["state"], "unknown", "{lost_row}");
    assert_ne!(lost_row["cleanup"], "confirmed_stopped", "{lost_row}");
    let unknown_events = events_after(&http, &unknown.id, 0, 100).await;
    strictly_increasing(&unknown_events);
    versions_complete(&db, &unknown_events, &lost).await;
    let last = *states_of(&unknown_events, &lost).last().unwrap();
    assert_eq!(last["state"], "unknown", "{last}");
    assert_ne!(last["detail"]["cleanup"], "confirmed_stopped", "{last}");
    let (status, detail) = http.get(&format!("/api/projects/{alpha}")).await;
    assert_eq!(status, 200);
    let entry = detail["activity"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == unknown.run.as_str())
        .expect("activity row")
        .clone();
    assert_eq!(entry["executions"]["unknown"], 1, "{entry}");
    let lost_span = spans(&db, &run_trace(&db, &unknown.run).await)
        .await
        .remove(&lost)
        .expect("unknown span");
    assert_eq!(
        lost_span["retentionPin"], 1,
        "an unknown span is pinned: {lost_span}"
    );

    writer.stop().expect("stop fixture writer");
    let rescued = "released fixture-owned writer gate and observed its stop marker";
    let stopped_lines = lines(&tick);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        lines(&tick),
        stopped_lines,
        "harness rescue stopped its writer"
    );
    let version = execution_state(&db, &lost).await["version"]
        .as_i64()
        .unwrap();
    let (status, abandoned) = call(
        &http,
        "execution.reconcile",
        &rid(),
        json!({"executionId": lost, "expectedVersion": version,
               "disposition": "abandoned", "evidence": [{"kind": "supervisor"}]}),
    )
    .await;
    ev.record(
        "unknown.reconciled",
        "http",
        json!({"status": status, "body": abandoned}),
    );
    assert_eq!(status, 200, "{abandoned}");
    assert_eq!(abandoned["data"]["outcome"], "abandoned_unknown");
    let reconciled = events_after(&http, &unknown.id, 0, 100).await;
    let history = states_of(&reconciled, &lost);
    assert!(
        history.iter().any(|e| e["state"] == "unknown"),
        "the unknown step stays in the history"
    );
    let resolution = of_kind(&reconciled, "execution.reconciled");
    assert_eq!(resolution.len(), 1, "{resolution:?}");
    assert_eq!(resolution[0]["detail"]["outcome"], "abandoned_unknown");
    assert_eq!(resolution[0]["executionId"], lost.as_str());
    let tail = reconciled.last().unwrap()["cursor"].as_i64().unwrap();
    frames_seen.extend(frames_until(&mut socket, &unknown.id, tail).await);

    // --- Reconnect after the restart: resume from a middle cursor.
    let full = events_after(&http, &stop.id, 0, 100).await;
    assert_eq!(
        full, before_restart,
        "stored events are stable across restarts"
    );
    let resumed = events_after(&http, &stop.id, middle, 2).await;
    let joined: Vec<Value> = before_restart
        .iter()
        .filter(|e| e["cursor"].as_i64().unwrap() <= middle)
        .cloned()
        .chain(resumed.iter().cloned())
        .collect();
    assert_eq!(
        joined, full,
        "no missing or duplicate steps across the reconnect"
    );
    ev.record(
        "A21.reconnect",
        "http",
        json!({"middle": middle, "before": cursors(&before_restart), "resumed": cursors(&resumed)}),
    );

    // --- Dropped and purged spans leave the authoritative history intact.
    let dropped_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runtime_logs WHERE target = 'tracing' AND message LIKE 'trace % dropped%'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let burst = admit(&http, &alpha, "idle").await;
    wait_run(&http, &burst.run).await;
    let dropped: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runtime_logs WHERE target = 'tracing' AND message LIKE 'trace % dropped%'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let purged = sqlx::query("DELETE FROM trace_spans WHERE trace_id = ?")
        .bind(&trace)
        .execute(&db)
        .await
        .unwrap()
        .rows_affected();
    let a09_after = events_after(&http, &a09.id, 0, 100).await;
    assert_eq!(a09_after, a09_before, "purged spans erase no event");
    let (status, receipt) = http
        .get(&format!(
            "/api/commands/v1/receipts/agent-a09?taskId={}",
            a09.id
        ))
        .await;
    assert_eq!(status, 202, "{receipt}");
    assert_eq!(receipt["executionId"], script_id.as_str());
    let (status, detail) = http
        .get(&format!(
            "/api/commands/v1/tasks/{}/executions/{script_id}",
            a09.id
        ))
        .await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["execution"]["script"]["failedChildren"], 2);
    let (status, detail) = http
        .get(&format!(
            "/api/commands/v1/tasks/{}/executions/{lost}",
            unknown.id
        ))
        .await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(
        detail["reconciliations"].as_array().unwrap().len(),
        1,
        "{detail}"
    );
    ev.record(
        "spans.lossy",
        "db",
        json!({"bufferCapacity": 1, "droppedLogsBefore": dropped_before, "droppedLogsAfter": dropped, "purgedSpans": purged}),
    );

    // --- Nothing secret in any desktop-facing record.
    let mut desktop = Vec::new();
    for task in [&a09.id, &verified.id, &stop.id, &unknown.id, &other.id] {
        desktop.extend(events_after(&http, task, 0, 100).await);
    }
    let span_rows: Vec<String> = sqlx::query_scalar(
        "SELECT COALESCE(attributes_json, '') || COALESCE(input_excerpt, '') || COALESCE(output_excerpt, '') \
         FROM trace_spans WHERE kind IN ('command', 'script', 'process', 'verification')",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    for (label, text) in [
        ("events", serde_json::to_string(&desktop).unwrap()),
        ("spans", span_rows.join("\n")),
        ("frames", serde_json::to_string(&frames_seen).unwrap()),
        ("detail", child_detail.to_string()),
    ] {
        assert!(leaks(&text).is_empty(), "{label} leak {:?}", leaks(&text));
    }
    for frame in &frames_seen {
        let keys: BTreeSet<&str> = frame
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            BTreeSet::from(["type", "task_id", "conversation_id", "cursor"]),
            "a frame is a notification only: {frame}"
        );
    }
    server.stop().await;

    let transcript = scrub(&ev.transcript(), &[PROVIDER_KEY, SECRET]);
    let events: Vec<Value> = serde_json::from_str(&transcript).unwrap();
    let desktop_lines: String = desktop
        .iter()
        .map(|e| format!("{}\n", scrub(&e.to_string(), &[PROVIDER_KEY, SECRET])))
        .collect();
    let dir = support::write_evidence(
        "desktop_traces",
        &json!({
            "scenario": "H16 inspect nested command executions and evidence in desktop traces (A09, A21)",
            "commit": head_commit(),
            "os": std::env::consts::OS,
            "osVersion": sw_version(),
            "arch": std::env::consts::ARCH,
            "backend": {"name": "process_supervisor", "policy": "seatbelt_label", "helperSha256": helper_sha},
            "model": "recorded OpenAI-compatible stream: an objective holding a JSON call list makes those tool calls, others answer text",
            "catalogHash": rushdino_common::commands::Catalog::compiled().hash(),
            "runtimeHome": "disposable tempdir ending in .rushdino, removed after the test",
            "crashPoints": {
                "serverRestart": "graceful stop with a domain running, restarted with a one-slot span buffer",
                "corruptJournal": "one journal byte flipped while the server was down",
                "spanPurge": "DELETE of the A09 trace's span rows, simulating retention and buffer loss",
            },
            "harnessRescue": [rescued],
            "desktopEvents": desktop.len(),
            "frames": frames_seen.len(),
            "verifiedTask": {"taskId": verified.id, "verifications": verifications.iter().map(|v| json!({"verificationId": v["verificationId"], "state": v["state"], "outcome": v["outcome"], "receiptSha256": v["receiptSha256"]})).collect::<Vec<_>>()},
            "notExercised": "SwiftUI rendering is covered by swift test and the packaged smoke",
        }),
        &events,
        "cargo build -p rushdino-supervisor && cargo test -p rushdino-cli --test it desktop_traces:: -- --nocapture\n",
        &[
            ("checks.txt", CHECKS.to_owned()),
            ("desktop-events.jsonl", desktop_lines),
        ],
    );
    eprintln!("evidence: {}", dir.display());
}

async fn task_version(http: &Http, task: &str) -> i64 {
    let (status, view) = call(http, "execution.get", &rid(), json!({"executionId": task})).await;
    assert_eq!(status, 200, "{view}");
    view["data"]["version"].as_i64().unwrap()
}

fn check_result(verification: &Value) -> &str {
    verification["checks"][0]["result"].as_str().unwrap()
}

fn sw_version() -> String {
    std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}
