//! The `coding_agent` tool drives a fake `claude` speaking Claude Code's
//! stream-json protocol, over a real WebSocket chat with a mock LLM:
//! a safe run, `--resume`, the child `PATH`,
//! a hung agent whose process group is killed on timeout, an agent that cannot write outside its project directory, a refused `/`, and a dangerous `Bash`
//! call: a safe one runs without a question, a dangerous one becomes a question in the chat that
//! the test allows once and denies once.
//! Writes the tool results to `$CARGO_TARGET_TMPDIR/coding_agent_runs.json`.
use crate::support;
use crate::support::signed::serve;

use std::{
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
case "$prompt" in
  *FENCE*)
    if echo leak > "$(cat outside.txt)/leak.txt" 2>/dev/null; then wrote=yes; else wrote=no; fi
    echo '{"type":"system","subtype":"init","session_id":"fake-session-1"}'
    printf '{"type":"result","subtype":"success","is_error":false,"result":"outside write: %s","session_id":"fake-session-1"}\n' "$wrote"
    read -r _
    exit 0
    ;;
esac
case "$prompt" in
  *DANGER*) cmd='rm -rf build-output' ;;
  *) cmd='python3 -c print(42)' ;;
esac
echo '{"type":"system","subtype":"init","session_id":"fake-session-1"}'
printf '{"type":"assistant","message":{"content":[{"type":"text","text":"Running it."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"%s"}}]}}\n' "$cmd"
case "$*" in
  *--permission-prompt-tool*)
    printf '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"%s"}}}\n' "$cmd"
    read -r reply
    case "$reply" in
      *'"behavior":"allow"'*)
        echo ran > ran.txt
        echo '{"type":"user","session_id":"fake-session-1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"42","is_error":false}]}}'
        echo '{"type":"result","subtype":"success","is_error":false,"result":"Command ran: 42","session_id":"fake-session-1"}'
        ;;
      *)
        echo '{"type":"result","subtype":"success","is_error":false,"result":"The command was denied.","session_id":"fake-session-1"}'
        ;;
    esac
    ;;
  *)
    echo ran > ran.txt
    echo '{"type":"user","session_id":"fake-session-1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"42","is_error":false}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"Command ran: 42","session_id":"fake-session-1"}'
    ;;
esac
read -r _
exit 0
"#;

const FAKE_PI: &str = r#"#!/bin/sh
read -r state
echo '{"type":"response","id":"rushdino-state","success":true,"data":{"sessionId":"pi-integration"}}'
read -r observer
echo '{"type":"response","id":"rushdino-observer","success":true,"data":{"commands":[{"name":"rushdino-permission-bridge-ready","source":"extension"}]}}'
read -r prompt
echo '{"type":"response","id":"rushdino-prompt","success":true,"data":{"disposition":"started"}}'
echo '{"type":"extension_ui_request","id":"permission","method":"confirm","title":"RushDino tool permission","message":"RUSHDINO_TOOL_PERMISSION:{\"toolName\":\"read\",\"input\":{\"path\":\"README.md\"}}"}'
read -r permission
case "$permission" in
  *'"confirmed":true'*) ;;
  *) exit 2 ;;
esac
echo '{"type":"tool_execution_start","toolCallId":"pi-tool","toolName":"read"}'
echo '{"type":"tool_execution_end","toolCallId":"pi-tool","toolName":"read","isError":false}'
echo '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"Pi inspected the project"}]}}'
echo '{"type":"agent_settled","aborted":false}'
cat >/dev/null
"#;

const FAKE_OPENCODE: &str = r#"#!/bin/sh
read -r initialize
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r session
echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ses_integration"}}'
read -r prompt
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ses_integration","update":{"sessionUpdate":"tool_call_update","toolCallId":"oc-tool","name":"read","status":"in_progress","rawInput":{"filePath":"README.md"}}}}'
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ses_integration","update":{"sessionUpdate":"tool_call_update","toolCallId":"oc-tool","status":"completed"}}}'
echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ses_integration","update":{"sessionUpdate":"agent_message_chunk","messageId":"m","content":{"type":"text","text":"OpenCode inspected the project"}}}}'
echo '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
cat >/dev/null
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

/// Sends `args` as the chat message (the mock turns it into the tool call), answers any
/// question with `decision`, waits for the reply and returns the questions asked.
async fn turn(base: &str, conversation_id: &str, args: Value, decision: &str) -> Vec<Value> {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(&ws_url).await.expect("connect websocket");
    socket
        .send(Message::Text(
            json!({"conversation_id": conversation_id, "message": args.to_string()}).to_string(),
        ))
        .await
        .expect("send chat");
    let mut questions = Vec::new();
    let finished = tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("input_request") => {
                    let answered = reqwest::Client::new()
                        .post(format!(
                            "{base}/api/input-requests/{}",
                            payload["request_id"].as_str().unwrap_or_default()
                        ))
                        .json(&json!({"status": "submitted", "values": {"decision": decision}}))
                        .send()
                        .await
                        .expect("answer the question");
                    assert!(answered.status().is_success(), "{answered:?}");
                    questions.push(payload);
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
    questions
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
async fn coding_agent_tool_runs_claude_code_without_asking() {
    let home = tempfile::tempdir().expect("home");
    let bin = tempfile::tempdir().expect("bin");
    let first_dir = tempfile::tempdir().expect("first workdir");
    let resumed_dir = tempfile::tempdir().expect("resumed workdir");
    let hang_dir = tempfile::tempdir().expect("hang workdir");
    support::fake_cli::install(bin.path(), "claude", FAKE_CLAUDE);
    support::fake_cli::install(bin.path(), "pi", FAKE_PI);
    support::fake_cli::install(bin.path(), "opencode", FAKE_OPENCODE);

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
        base_url: Some(mock),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "coding-mock".to_owned(),
        model: "mock".to_owned(),
    });
    config.coding_agents.bin_dirs = vec![bin.path().to_path_buf()];
    let app = support::build_test_app(home.path(), config, CredentialsConfig::default()).await;
    let base = serve(app).await;

    let run = |dir: &Path, prompt: &str| json!({"agent": "claude-code", "prompt": prompt, "cwd": dir.display().to_string()});

    let questions = turn(&base, "desktop", run(first_dir.path(), "print 42"), "allow").await;
    assert!(questions.is_empty(), "{questions:?}");
    let first = last_tool_result(&requests);
    assert_eq!(read(first_dir.path(), "ran.txt").trim(), "ran");
    for expected in [
        "session_id: fake-session-1",
        "status: success",
        "- Bash: python3 -c print(42)",
        "Command ran: 42",
    ] {
        assert!(first.contains(expected), "{expected:?} in {first}");
    }
    let args = read(first_dir.path(), "args.txt");
    assert!(args.contains("--permission-prompt-tool stdio"), "{args}");
    assert!(args.contains("--permission-mode acceptEdits"), "{args}");
    assert!(
        args.contains("--tools Read,Edit,Write,Glob,Grep,Bash"),
        "{args}"
    );
    assert!(!args.contains("--resume"), "{args}");
    let child_path = read(first_dir.path(), "path.txt");
    assert!(
        child_path.starts_with(&bin.path().display().to_string()),
        "{child_path}"
    );

    let mut resumed_run = run(resumed_dir.path(), "print 42 again");
    resumed_run["resume_session_id"] = json!("fake-session-1");
    turn(&base, "desktop", resumed_run, "allow").await;
    let resumed = last_tool_result(&requests);
    assert_eq!(read(resumed_dir.path(), "ran.txt").trim(), "ran");
    assert!(resumed.contains("Command ran: 42"), "{resumed}");
    let args = read(resumed_dir.path(), "args.txt");
    assert!(args.contains("--resume fake-session-1"), "{args}");

    let mut hang = run(hang_dir.path(), "HANG");
    hang["timeout_secs"] = json!(2);
    let started = Instant::now();
    turn(&base, "desktop", hang, "allow").await;
    let timed_out = last_tool_result(&requests);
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

    if rushdino_agent::seatbelt::available() {
        let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("coding_agent_fence");
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&outside).expect("outside dir");
        let fence_dir = tempfile::tempdir().expect("fence workdir");
        std::fs::write(
            fence_dir.path().join("outside.txt"),
            outside.canonicalize().unwrap().display().to_string(),
        )
        .expect("outside path");
        turn(&base, "desktop", run(fence_dir.path(), "FENCE"), "allow").await;
        let fenced = last_tool_result(&requests);
        assert!(fenced.contains("outside write: no"), "{fenced}");
        assert!(
            !outside.join("leak.txt").exists(),
            "the coding agent wrote outside its project directory"
        );
    }

    turn(
        &base,
        "desktop",
        run(Path::new("/"), "edit everything"),
        "allow",
    )
    .await;
    let refused = last_tool_result(&requests);
    assert!(
        refused.contains("coding agent cwd is not allowed: /"),
        "{refused}"
    );

    let allowed_dir = tempfile::tempdir().expect("allowed workdir");
    let questions = turn(
        &base,
        "desktop",
        run(allowed_dir.path(), "DANGER then allow"),
        "allow",
    )
    .await;
    let allowed = last_tool_result(&requests);
    assert_eq!(questions.len(), 1, "{questions:?}");
    let spec = &questions[0]["payload"]["spec"];
    assert_eq!(spec["title"], "Main wants to run a risky command", "{spec}");
    assert!(
        spec["description"].as_str().is_some_and(|text| {
            text.starts_with("rm -rf build-output") && text.contains("it deletes files recursively")
        }),
        "{spec}"
    );
    assert_eq!(read(allowed_dir.path(), "ran.txt").trim(), "ran");
    assert!(allowed.contains("Command ran: 42"), "{allowed}");

    let denied_dir = tempfile::tempdir().expect("denied workdir");
    let questions = turn(
        &base,
        "desktop",
        run(denied_dir.path(), "DANGER then deny"),
        "deny",
    )
    .await;
    let denied = last_tool_result(&requests);
    assert_eq!(questions.len(), 1, "{questions:?}");
    assert!(!denied_dir.path().join("ran.txt").exists());
    assert!(denied.contains("The command was denied."), "{denied}");

    let fenced_runs = usize::from(rushdino_agent::seatbelt::available());
    let spans = coding_agent_spans(&base, 6 + fenced_runs).await;
    let by_prompt = |prompt: &str| {
        spans
            .iter()
            .find(|span| span["inputExcerpt"] == prompt)
            .unwrap_or_else(|| panic!("coding_agent_run for {prompt:?}: {spans:?}"))
    };
    let approved_span = by_prompt("print 42");
    assert_eq!(approved_span["status"], "ok", "{approved_span}");
    assert_eq!(approved_span["name"], "claude-code");
    // Verifies the production tool -> broker -> adapter -> trace API binding.
    let detail: Value = reqwest::get(format!(
        "{base}/api/traces/{}",
        approved_span["traceId"].as_str().unwrap()
    ))
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    let external_tool = detail["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| {
            span["parentSpanId"] == approved_span["spanId"]
                && span["kind"] == "tool_call"
                && span["name"] == "Bash"
        })
        .expect("external tool persisted under the coding agent run");
    assert_eq!(external_tool["status"], "ok", "{external_tool}");
    assert_eq!(external_tool["outputExcerpt"], "42");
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

    let pi_dir = tempfile::tempdir().unwrap();
    let pi_questions = turn(
        &base,
        "desktop",
        json!({"agent":"pi", "prompt":"inspect with Pi", "cwd":pi_dir.path()}),
        "allow",
    )
    .await;
    assert!(pi_questions.is_empty());
    let pi_result = last_tool_result(&requests);
    assert!(pi_result.contains("agent: pi"), "{pi_result}");
    assert!(pi_result.contains("status: success"), "{pi_result}");
    assert!(
        pi_result.contains("Pi inspected the project"),
        "{pi_result}"
    );
    assert!(
        home.path().join("coding_agents/pi").is_dir(),
        "Pi state must use the configured disposable runtime home"
    );
    let opencode_dir = tempfile::tempdir().unwrap();
    let opencode_questions = turn(
        &base,
        "desktop",
        json!({"agent":"opencode", "prompt":"inspect with OpenCode", "cwd":opencode_dir.path()}),
        "allow",
    )
    .await;
    assert!(opencode_questions.is_empty());
    let opencode_result = last_tool_result(&requests);
    for expected in [
        "agent: opencode",
        "session_id: ses_integration",
        "status: success",
        "- read: README.md",
        "OpenCode inspected the project",
    ] {
        assert!(
            opencode_result.contains(expected),
            "{expected:?} in {opencode_result}"
        );
    }
    let all_spans = coding_agent_spans(&base, 8 + fenced_runs).await;
    assert!(all_spans
        .iter()
        .any(|span| span["name"] == "pi" && span["status"] == "ok"));
    assert!(all_spans
        .iter()
        .any(|span| span["name"] == "opencode" && span["status"] == "ok"));

    let artifact = json!({
        "first": first,
        "resumed": resumed,
        "allowed": allowed,
        "denied": denied,
        "timed_out": timed_out,
        "refused": refused,
        "spans": spans,
        "pi": pi_result,
        "opencode": opencode_result,
        "all_spans": all_spans,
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
