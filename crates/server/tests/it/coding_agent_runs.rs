//! The `coding_agent` tool drives a fake `claude` speaking Claude Code's
//! stream-json protocol, over a real WebSocket chat with a mock LLM:
//! approved and denied permission prompts, `--resume`, the child `PATH`,
//! a hung agent whose process group is killed on timeout, and a refused `/`.
//! Writes the tool results to `$CARGO_TARGET_TMPDIR/coding_agent_runs.json`.
use crate::support;

use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{extract::State, routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message};

const FAKE_CLAUDE: &str = r#"#!/bin/sh
echo "$@" > args.txt
echo "$PATH" > path.txt
read -r prompt
case "$prompt" in
  *HANG*)
    sleep 60 &
    echo $! > child.pid
    sleep 60
    ;;
esac
echo '{"type":"system","subtype":"init","session_id":"fake-session-1"}'
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Running it."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"python3 -c print(42)"}}]}}'
echo '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"python3 -c print(42)"}}}'
read -r reply
case "$reply" in
  *'"behavior":"allow"'*)
    echo ran > approved.txt
    echo '{"type":"result","subtype":"success","is_error":false,"result":"Command ran: 42","session_id":"fake-session-1"}'
    ;;
  *)
    echo '{"type":"result","subtype":"success","is_error":false,"result":"The command was denied.","session_id":"fake-session-1"}'
    ;;
esac
read -r _
"#;

type Requests = Arc<Mutex<Vec<Value>>>;

async fn mock_completions(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let chunk = if last["role"] == "tool" {
        json!({"choices": [{"index": 0, "delta": {"content": "coding agent finished"}, "finish_reason": "stop"}]})
    } else {
        let call = json!({
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "coding_agent", "arguments": last["content"].as_str().unwrap_or("{}")},
        });
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [call]}, "finish_reason": "tool_calls"}]})
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

/// Sends `args` as the chat message (the mock turns it into the tool call),
/// answers any approval with `approve`, and returns the approvals seen.
async fn turn(base: &str, conversation_id: &str, args: Value, approve: bool) -> Vec<Value> {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(&ws_url).await.expect("connect websocket");
    socket
        .send(Message::Text(
            json!({"conversation_id": conversation_id, "message": args.to_string()}).to_string(),
        ))
        .await
        .expect("send chat");
    let mut approvals = Vec::new();
    let finished = tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("approval_request") => {
                    let reply = json!({
                        "type": "approval_response",
                        "request_id": payload["request_id"],
                        "approved": approve,
                    });
                    approvals.push(payload);
                    socket
                        .send(Message::Text(reply.to_string()))
                        .await
                        .expect("send approval");
                }
                Some("assistant_message") => return,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await;
    finished.expect("reply within timeout");
    let _ = socket.close(None).await;
    approvals
}

fn last_tool_result(requests: &Requests) -> String {
    let requests = requests.lock().unwrap();
    let messages = requests.last().expect("llm request")["messages"].clone();
    messages
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_else(|| panic!("no tool result in {messages}"))
        .to_owned()
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

fn running(pid: &str) -> bool {
    let output = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .expect("ps");
    let state = String::from_utf8_lossy(&output.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

#[tokio::test]
async fn coding_agent_tool_runs_claude_code_through_the_approval_gate() {
    let home = tempfile::tempdir().expect("home");
    let bin = tempfile::tempdir().expect("bin");
    let approved_dir = tempfile::tempdir().expect("approved workdir");
    let denied_dir = tempfile::tempdir().expect("denied workdir");
    let hang_dir = tempfile::tempdir().expect("hang workdir");
    let claude = bin.path().join("claude");
    std::fs::write(&claude, FAKE_CLAUDE).expect("write fake claude");
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let requests: Requests = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(requests.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "coding-mock".to_owned(),
        name: "coding-mock".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "mock".to_owned(),
        base_url: Some(mock),
    }];
    config.default_profile_id = Some("coding-mock".to_owned());
    config.coding_agents.bin_dirs = vec![bin.path().to_path_buf()];
    let app = support::build_test_app(home.path(), config, CredentialsConfig::default()).await;
    let base = serve(app).await;

    let run = |dir: &Path, prompt: &str| json!({"agent": "claude-code", "prompt": prompt, "cwd": dir.display().to_string()});

    let approvals = turn(&base, "desktop", run(approved_dir.path(), "print 42"), true).await;
    let approved = last_tool_result(&requests);
    assert_eq!(approvals.len(), 1, "{approvals:?}");
    assert_eq!(approvals[0]["tool"], "claude-code:Bash");
    assert_eq!(approvals[0]["args"]["command"], "python3 -c print(42)");
    assert_eq!(
        approvals[0]["args"]["cwd"],
        approved_dir.path().display().to_string()
    );
    assert_eq!(read(approved_dir.path(), "approved.txt").trim(), "ran");
    for expected in [
        "session_id: fake-session-1",
        "status: success",
        "- Bash: python3 -c print(42)",
        "Command ran: 42",
    ] {
        assert!(approved.contains(expected), "{expected:?} in {approved}");
    }
    let args = read(approved_dir.path(), "args.txt");
    assert!(args.contains("--permission-mode acceptEdits"), "{args}");
    assert!(args.contains("--permission-prompt-tool stdio"), "{args}");
    assert!(
        args.contains("--tools Read,Edit,Write,Glob,Grep,Bash"),
        "{args}"
    );
    assert!(!args.contains("--resume"), "{args}");
    let child_path = read(approved_dir.path(), "path.txt");
    assert!(
        child_path.starts_with(&bin.path().display().to_string()),
        "{child_path}"
    );

    let mut resumed = run(denied_dir.path(), "print 42 again");
    resumed["resume_session_id"] = json!("fake-session-1");
    let approvals = turn(&base, "desktop", resumed, false).await;
    let denied = last_tool_result(&requests);
    assert_eq!(approvals.len(), 1, "{approvals:?}");
    assert!(!denied_dir.path().join("approved.txt").exists());
    assert!(denied.contains("The command was denied."), "{denied}");
    let args = read(denied_dir.path(), "args.txt");
    assert!(args.contains("--resume fake-session-1"), "{args}");

    let mut hang = run(hang_dir.path(), "HANG");
    hang["timeout_secs"] = json!(2);
    let started = Instant::now();
    let approvals = turn(&base, "desktop", hang, true).await;
    let timed_out = last_tool_result(&requests);
    assert!(approvals.is_empty(), "{approvals:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(timed_out.contains("status: error"), "{timed_out}");
    assert!(timed_out.contains("timed out after 2s"), "{timed_out}");
    let orphan = read(hang_dir.path(), "child.pid");
    assert!(
        !orphan.trim().is_empty(),
        "fake agent never started its child"
    );
    assert!(
        !running(orphan.trim()),
        "background child {orphan} outlived the run"
    );

    let approvals = turn(
        &base,
        "desktop",
        run(Path::new("/"), "edit everything"),
        true,
    )
    .await;
    let refused = last_tool_result(&requests);
    assert!(approvals.is_empty(), "{approvals:?}");
    assert!(
        refused.contains("coding agent cwd is not allowed: /"),
        "{refused}"
    );

    let spans = coding_agent_spans(&base, 4).await;
    let by_prompt = |prompt: &str| {
        spans
            .iter()
            .find(|span| span["inputExcerpt"] == prompt)
            .unwrap_or_else(|| panic!("coding_agent_run for {prompt:?}: {spans:?}"))
    };
    let approved_span = by_prompt("print 42");
    assert_eq!(approved_span["status"], "ok", "{approved_span}");
    assert_eq!(approved_span["name"], "claude-code");
    assert!(
        approved_span["durationMs"].as_i64().is_some(),
        "{approved_span}"
    );
    let hang_span = by_prompt("HANG");
    assert_eq!(hang_span["status"], "error", "{hang_span}");
    assert_eq!(hang_span["failureClass"], "timeout", "{hang_span}");
    assert!(
        hang_span["durationMs"].as_i64().unwrap_or(0) >= 2_000,
        "{hang_span}"
    );
    let refused_span = by_prompt("edit everything");
    assert_eq!(refused_span["status"], "error", "{refused_span}");
    assert_eq!(refused_span["failureClass"], "tool_error", "{refused_span}");

    let artifact = json!({
        "approved": approved,
        "denied": denied,
        "timed_out": timed_out,
        "refused": refused,
        "spans": spans,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("coding_agent_runs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap()).expect("artifact");
}

/// `coding_agent_run` spans from desktop turn traces, each parented to its turn root.
async fn coding_agent_spans(base: &str, expected: usize) -> Vec<Value> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list: Value =
                reqwest::get(format!("{base}/api/traces?conversationId=desktop&limit=50"))
                    .await
                    .expect("list traces")
                    .json()
                    .await
                    .expect("traces json");
            let mut spans = Vec::new();
            for root in list["items"].as_array().cloned().unwrap_or_default() {
                let trace_id = root["traceId"].as_str().unwrap_or_default();
                let detail: Value = reqwest::get(format!("{base}/api/traces/{trace_id}"))
                    .await
                    .expect("get trace")
                    .json()
                    .await
                    .expect("trace json");
                for span in detail["spans"].as_array().cloned().unwrap_or_default() {
                    if span["kind"] == "coding_agent_run" {
                        assert_eq!(span["parentSpanId"], root["rootSpanId"], "{span}");
                        spans.push(span);
                    }
                }
            }
            if spans.len() == expected && spans.iter().all(|s| s["status"] != "running") {
                return spans;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("coding agent spans close")
}
