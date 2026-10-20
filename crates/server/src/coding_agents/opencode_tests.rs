use super::*;

use std::{
    path::PathBuf,
    process::Command as StdCommand,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use rushdino_agent::{
    coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink},
    system_broker::ToolPermission,
    CodingAgentTask,
};
use serde_json::{json, Value};

/// An ACP agent standing in for `opencode acp`. The prompt text picks the scenario; every
/// message it receives is appended to `requests.jsonl` in its working directory.
const FAKE_OPENCODE: &str = r#"#!/usr/bin/env python3
import json, os, sys, time
open('argv.json', 'w').write(json.dumps({'argv': sys.argv[1:], 'config': os.environ.get('OPENCODE_CONFIG_CONTENT'), 'autoupdate': os.environ.get('OPENCODE_DISABLE_AUTOUPDATE')}))
open('pid.txt', 'w').write(str(os.getpid()))
def send(message):
    sys.stdout.write(json.dumps(dict(jsonrpc='2.0', **message)) + '\n'); sys.stdout.flush()
def update(session, body):
    send({'method': 'session/update', 'params': {'sessionId': session, 'update': body}})
def receive():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    message = json.loads(line)
    open('requests.jsonl', 'a').write(json.dumps(message) + '\n')
    return message
session = None
while True:
    message = receive()
    method, mid, params = message.get('method'), message.get('id'), message.get('params', {})
    if method == 'initialize':
        send({'id': mid, 'result': {'protocolVersion': 1, 'agentCapabilities': {'loadSession': True}}})
    elif method == 'session/new':
        session = 'ses_fake1'
        send({'id': mid, 'result': {'sessionId': session}})
    elif method == 'session/load':
        if params.get('sessionId') != 'ses_known':
            send({'id': mid, 'error': {'code': -32602, 'message': 'Invalid params: session not found'}})
            continue
        session = 'ses_known'
        update(session, {'sessionUpdate': 'agent_message_chunk', 'messageId': 'old', 'content': {'type': 'text', 'text': 'REPLAYED'}})
        update(session, {'sessionUpdate': 'tool_call', 'toolCallId': 'old_call', 'name': 'shell', 'kind': 'execute', 'status': 'completed', 'rawInput': {'command': 'old'}})
        send({'id': mid, 'result': {}})
    elif method == 'session/prompt':
        prompt = params['prompt'][0]['text']
        if prompt == 'HANG':
            open('child_pid.txt', 'w').write(str(os.fork() or os.getpid()))
            time.sleep(60)
        if prompt == 'AUTH':
            send({'id': mid, 'error': {'code': -32000, 'message': 'Authentication required: provider authentication required'}})
            continue
        update(session, {'sessionUpdate': 'tool_call', 'toolCallId': 'call_1', 'name': 'shell', 'title': 'shell', 'kind': 'execute', 'status': 'pending', 'rawInput': {'cwd': '.'}})
        update(session, {'sessionUpdate': 'tool_call_update', 'toolCallId': 'call_1', 'status': 'in_progress', 'kind': 'execute', 'title': 'echo hi', 'rawInput': {'command': 'echo hi', 'cwd': '.'}})
        if os.path.exists('hold'):
            while not os.path.exists('release'):
                time.sleep(0.02)
        send({'id': 0, 'method': 'session/request_permission', 'params': {'sessionId': session, 'toolCall': {'toolCallId': 'call_1', 'name': 'shell', 'title': 'echo hi', 'kind': 'execute', 'rawInput': {'command': 'echo hi', 'cwd': '.'}}, 'options': [{'optionId': 'once', 'kind': 'allow_once', 'name': 'Allow once'}, {'optionId': 'always', 'kind': 'allow_always', 'name': 'Always allow'}, {'optionId': 'reject', 'kind': 'reject_once', 'name': 'Reject'}]}})
        send({'id': 7, 'method': 'fs/read_text_file', 'params': {'sessionId': session, 'path': '/etc/hosts'}})
        answers = {}
        while len(answers) < 2:
            answer = receive()
            answers[answer.get('id')] = answer
        outcome = answers[0]['result']['outcome']
        open('permission.json', 'w').write(json.dumps(outcome))
        if outcome.get('optionId') == 'once':
            update(session, {'sessionUpdate': 'tool_call_update', 'toolCallId': 'call_1', 'status': 'completed', 'content': [{'type': 'content', 'content': {'type': 'text', 'text': 'hi'}}]})
            update(session, {'sessionUpdate': 'tool_call', 'toolCallId': 'call_2', 'name': 'subagent', 'title': 'Inspect', 'kind': 'other', 'status': 'in_progress', 'rawInput': {'description': 'Inspect the code'}})
            update(session, {'sessionUpdate': 'tool_call_update', 'toolCallId': 'call_2', 'status': 'completed', 'content': []})
            update(session, {'sessionUpdate': 'agent_message_chunk', 'messageId': 'm1', 'content': {'type': 'text', 'text': 'thinking aloud'}})
            update(session, {'sessionUpdate': 'agent_message_chunk', 'messageId': 'm2', 'content': {'type': 'text', 'text': 'Ran '}})
            update(session, {'sessionUpdate': 'agent_message_chunk', 'messageId': 'm2', 'content': {'type': 'text', 'text': 'echo hi.'}})
            send({'id': mid, 'result': {'stopReason': 'end_turn'}})
        else:
            update(session, {'sessionUpdate': 'tool_call_update', 'toolCallId': 'call_1', 'status': 'failed', 'content': [{'type': 'content', 'content': {'type': 'text', 'text': 'The user declined this tool call'}}]})
            send({'id': mid, 'result': {'stopReason': 'cancelled'}})
"#;

#[derive(Default)]
struct RecordingSink(Mutex<Vec<CodingAgentEvent>>);

impl RecordingSink {
    fn snapshot(&self) -> Vec<CodingAgentEvent> {
        self.0.lock().unwrap().clone()
    }
}

impl CodingAgentEventSink for RecordingSink {
    fn record(&self, event: CodingAgentEvent) {
        self.0.lock().unwrap().push(event);
    }
}

struct Decide {
    allow: bool,
    calls: Mutex<Vec<(String, Value)>>,
}

#[async_trait]
impl ToolPermission for Decide {
    async fn decide(&self, tool: &str, input: &Value) -> std::result::Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push((tool.to_owned(), input.clone()));
        if self.allow {
            Ok(())
        } else {
            Err("denied by the user".to_owned())
        }
    }
}

fn task(cwd: &Path, prompt: &str) -> CodingAgentTask {
    CodingAgentTask {
        agent: "opencode".to_owned(),
        prompt: prompt.to_owned(),
        cwd: cwd.to_path_buf(),
        resume_session_id: None,
        timeout_secs: 10,
        session_id: None,
        conversation_id: None,
        run_id: None,
        permission: None,
        events: None,
        env: Vec::new(),
    }
}

fn install(dir: &Path) -> PathBuf {
    crate::coding_agents::fake_cli::install(dir, "opencode", FAKE_OPENCODE)
}

async fn run_in(dir: &Path, task: &CodingAgentTask) -> Result<CodingAgentOutcome> {
    let binary = install(dir);
    let home = tempfile::tempdir().unwrap();
    run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        dir,
        task,
        home.path(),
    )
    .await
}

fn requests(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("requests.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn read_json(dir: &Path, name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join(name)).unwrap()).unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn asks_rushdino_before_shell_commands_and_streams_tool_events() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let recorder = Arc::new(RecordingSink::default());
    let permission = Arc::new(Decide {
        allow: true,
        calls: Mutex::default(),
    });
    let mut task = task(&cwd, "run echo");
    task.events = Some(recorder.clone());
    task.permission = Some(permission.clone());
    std::fs::write(cwd.join("hold"), "").unwrap();

    let run = {
        let cwd = cwd.clone();
        let task = task.clone();
        tokio::spawn(async move { run_in(&cwd, &task).await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while recorder.snapshot().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the tool start streams while the agent is still running");
    assert!(!run.is_finished());
    std::fs::write(cwd.join("release"), "").unwrap();
    let outcome = run.await.unwrap().unwrap();

    assert!(!outcome.is_error, "{outcome:?}");
    assert_eq!(outcome.result, "Ran echo hi.");
    assert_eq!(outcome.agent_session_id.as_deref(), Some("ses_fake1"));
    assert_eq!(
        outcome.activity,
        ["shell: echo hi", "subagent: Inspect the code"]
    );

    let launch = read_json(&cwd, "argv.json");
    assert_eq!(launch["argv"], json!(["acp"]));
    assert_eq!(launch["autoupdate"], "1");
    let config: Value = serde_json::from_str(launch["config"].as_str().unwrap()).unwrap();
    assert_eq!(config["permission"]["shell"], "ask");

    let calls = permission.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "Bash");
    assert_eq!(calls[0].1["command"], "echo hi");
    assert_eq!(read_json(&cwd, "permission.json")["optionId"], "once");

    let sent = requests(&cwd);
    let methods: Vec<_> = sent.iter().filter_map(|m| m["method"].as_str()).collect();
    assert_eq!(methods, ["initialize", "session/new", "session/prompt"]);
    assert_eq!(sent[1]["params"]["cwd"], cwd.display().to_string());
    assert_eq!(sent[1]["params"]["mcpServers"], json!([]));
    assert_eq!(sent[2]["params"]["prompt"][0]["text"], "run echo");
    let unsupported = sent.iter().find(|m| m["id"] == 7).expect("fs answer");
    assert_eq!(unsupported["error"]["code"], -32601);

    let events = recorder.snapshot();
    let kinds: Vec<_> = events.iter().map(|e| e.kind.clone()).collect();
    assert_eq!(
        kinds,
        [
            CodingAgentEventKind::ToolStarted,
            CodingAgentEventKind::ToolFinished,
            CodingAgentEventKind::SubagentStarted,
            CodingAgentEventKind::SubagentFinished,
        ]
    );
    assert_eq!(events[0].name.as_deref(), Some("shell"));
    assert_eq!(events[0].detail.as_deref(), Some("echo hi"));
    assert_eq!(events[0].session_id.as_deref(), Some("ses_fake1"));
    assert_eq!(events[1].is_error, Some(false));
    assert_eq!(events[1].detail.as_deref(), Some("hi"));
    assert_eq!(
        events[0].source_id.as_deref(),
        Some("ses_fake1:call_1:tool_started")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_denied_command_rejects_the_tool_call_and_reports_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let recorder = Arc::new(RecordingSink::default());
    let mut task = task(&cwd, "run echo");
    task.events = Some(recorder.clone());
    task.permission = Some(Arc::new(Decide {
        allow: false,
        calls: Mutex::default(),
    }));

    let outcome = run_in(&cwd, &task).await.unwrap();

    assert!(outcome.is_error);
    assert!(outcome.result.contains("cancelled"), "{}", outcome.result);
    assert_eq!(read_json(&cwd, "permission.json")["optionId"], "reject");
    let finished = recorder
        .snapshot()
        .into_iter()
        .find(|e| e.kind == CodingAgentEventKind::ToolFinished)
        .expect("tool finished");
    assert_eq!(finished.is_error, Some(true));
}

#[cfg(unix)]
#[tokio::test]
async fn without_a_permission_handler_it_allows_tools_without_widening_config() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();

    let outcome = run_in(&cwd, &task(&cwd, "run echo")).await.unwrap();

    assert!(!outcome.is_error, "{outcome:?}");
    assert_eq!(read_json(&cwd, "permission.json")["optionId"], "once");
    assert_eq!(read_json(&cwd, "argv.json")["config"], Value::Null);
}

#[cfg(unix)]
#[tokio::test]
async fn resume_loads_the_session_and_ignores_its_replayed_history() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let recorder = Arc::new(RecordingSink::default());
    let mut task = task(&cwd, "run echo");
    task.events = Some(recorder.clone());
    task.resume_session_id = Some("ses_known".to_owned());

    let outcome = run_in(&cwd, &task).await.unwrap();

    assert_eq!(outcome.agent_session_id.as_deref(), Some("ses_known"));
    assert!(!outcome.result.contains("REPLAYED"), "{}", outcome.result);
    assert!(!outcome.activity.iter().any(|line| line.contains("old")));
    assert!(recorder
        .snapshot()
        .iter()
        .all(|e| e.tool_call_id.as_deref() != Some("old_call")));
    let sent = requests(&cwd);
    assert_eq!(sent[1]["method"], "session/load");
    assert_eq!(sent[1]["params"]["sessionId"], "ses_known");
    assert_eq!(sent[1]["params"]["cwd"], cwd.display().to_string());
}

#[cfg(unix)]
#[tokio::test]
async fn resume_reports_an_unknown_session() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let mut task = task(&cwd, "run echo");
    task.resume_session_id = Some("ses_missing".to_owned());

    let error = run_in(&cwd, &task).await.unwrap_err();

    assert!(error.to_string().contains("session not found"), "{error}");
}

#[cfg(unix)]
#[tokio::test]
async fn resume_refuses_a_session_id_that_is_not_opaque() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let mut task = task(&cwd, "run echo");
    task.resume_session_id = Some("../ses".to_owned());

    let error = run_in(&cwd, &task).await.unwrap_err();

    assert!(matches!(error, AppError::Validation(_)), "{error}");
    assert!(!cwd.join("argv.json").exists(), "the CLI must not start");
}

#[cfg(unix)]
#[tokio::test]
async fn an_authentication_error_tells_the_user_to_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();

    let outcome = run_in(&cwd, &task(&cwd, "AUTH")).await.unwrap();

    assert!(outcome.is_error);
    assert!(
        outcome.result.contains("Authentication required"),
        "{}",
        outcome.result
    );
    assert!(
        outcome.result.contains("opencode auth login"),
        "{}",
        outcome.result
    );
}

#[cfg(unix)]
#[tokio::test]
async fn timeout_kills_the_agent_and_its_children() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let mut task = task(&cwd, "HANG");
    task.timeout_secs = 1;
    let started = Instant::now();

    let outcome = run_in(&cwd, &task).await.unwrap();

    assert!(started.elapsed() < Duration::from_secs(8));
    assert!(outcome.is_error);
    assert!(
        outcome.result.contains("timed out after 1s"),
        "{}",
        outcome.result
    );
    for file in ["pid.txt", "child_pid.txt"] {
        let pid = std::fs::read_to_string(cwd.join(file)).unwrap();
        assert!(
            !process_is_running(pid.trim()),
            "{file} {pid} outlived the run"
        );
    }
}

#[cfg(unix)]
fn process_is_running(pid: &str) -> bool {
    let output = StdCommand::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .expect("ps");
    let state = String::from_utf8_lossy(&output.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

/// A chat-completions server whose model runs one shell command, then answers.
const FAKE_MODEL: &str = r#"
import json, http.server, sys
class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers['content-length'])))
        messages = body.get('messages', [])
        if not body.get('tools'):
            delta = {'role': 'assistant', 'content': 'Title'}; finish = 'stop'
        elif not any(m['role'] == 'tool' for m in messages):
            arguments = json.dumps({'command': sys.argv[2], 'description': 'Run it'})
            delta = {'role': 'assistant', 'tool_calls': [{'index': 0, 'id': 'call_1', 'type': 'function', 'function': {'name': 'shell', 'arguments': arguments}}]}; finish = 'tool_calls'
        else:
            delta = {'role': 'assistant', 'content': 'LIVE DONE'}; finish = 'stop'
        self.send_response(200); self.send_header('content-type', 'text/event-stream'); self.end_headers()
        for chunk in [{'choices': [{'index': 0, 'delta': delta}]}, {'choices': [{'index': 0, 'delta': {}, 'finish_reason': finish}]}]:
            chunk.update({'id': 'x', 'object': 'chat.completion.chunk', 'created': 0, 'model': 'm1'})
            self.wfile.write(b'data: ' + json.dumps(chunk).encode() + b'\n\n')
        self.wfile.write(b'data: [DONE]\n\n')
http.server.ThreadingHTTPServer(('127.0.0.1', int(sys.argv[1])), Handler).serve_forever()
"#;

/// Drives the installed OpenCode against a local fake model, inside the real fence:
/// `RUSHDINO_OPENCODE_BIN=$(which opencode) cargo test -p rushdino-server --lib
/// live_opencode -- --ignored`. Writes `target/tmp/opencode_live.json`.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs an installed OpenCode"]
async fn live_opencode_asks_before_a_fenced_shell_command() {
    let binary =
        PathBuf::from(std::env::var("RUSHDINO_OPENCODE_BIN").expect("RUSHDINO_OPENCODE_BIN"));
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let outside = dirs::home_dir()
        .unwrap()
        .join(format!(".rushdino-fence-probe-{port}"));
    let command = format!(
        "echo inside > inside.txt; echo outside > {} || echo refused > refused.txt",
        outside.display()
    );
    let mut model = StdCommand::new("python3")
        .args(["-I", "-c", FAKE_MODEL, &port.to_string(), &command])
        .spawn()
        .expect("fake model");
    let config = cwd.join("model.json");
    std::fs::write(
        &config,
        json!({
            "model": "fake/m1",
            "small_model": "fake/m1",
            "provider": {"fake": {
                "npm": "@ai-sdk/openai-compatible",
                "options": {"baseURL": format!("http://127.0.0.1:{port}/v1"), "apiKey": "x"},
                "models": {"m1": {"name": "M1", "tool_call": true}},
            }},
        })
        .to_string(),
    )
    .unwrap();
    let recorder = Arc::new(RecordingSink::default());
    let permission = Arc::new(Decide {
        allow: true,
        calls: Mutex::default(),
    });
    let mut task = task(&cwd, "Run the command.");
    task.timeout_secs = 120;
    task.events = Some(recorder.clone());
    task.permission = Some(permission.clone());
    task.env = vec![("OPENCODE_CONFIG".to_owned(), config.display().to_string())];
    let runtime_home = tempfile::tempdir().unwrap();

    let outcome = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        &cwd,
        &task,
        runtime_home.path(),
    )
    .await;
    let _ = model.kill();
    let _ = model.wait();
    let outcome = outcome.expect("live run");
    let outside_written = outside.exists();
    let _ = std::fs::remove_file(&outside);

    let calls = permission.calls.lock().unwrap().clone();
    let artifact = json!({
        "outcome": {"is_error": outcome.is_error, "result": outcome.result, "activity": outcome.activity, "session": outcome.agent_session_id},
        "permission_calls": calls.iter().map(|(tool, input)| json!({"tool": tool, "input": input})).collect::<Vec<_>>(),
        "events": recorder.snapshot(),
        "inside_written": cwd.join("inside.txt").exists(),
        "outside_written": outside_written,
        "refused": cwd.join("refused.txt").exists(),
        "fenced": seatbelt::available(),
    });
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/opencode_live.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap()).unwrap();

    assert!(!outcome.is_error, "{artifact}");
    assert_eq!(outcome.result, "LIVE DONE");
    assert_eq!(calls.len(), 1, "{artifact}");
    assert_eq!(calls[0].0, "Bash");
    assert_eq!(calls[0].1["command"], command);
    assert!(cwd.join("inside.txt").exists(), "{artifact}");
    if seatbelt::available() {
        assert!(!outside_written, "{artifact}");
        assert!(cwd.join("refused.txt").exists(), "{artifact}");
    }
}
