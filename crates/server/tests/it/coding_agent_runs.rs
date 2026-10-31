//! `POST /api/coding-sessions` (what `rushdino session code` calls) drives a fake `claude`
//! speaking Claude Code's stream-json protocol: a safe run, `--resume`, the child `PATH`, a hung
//! agent whose process group is killed on timeout, an agent that cannot write outside its
//! project directory, a refused `/`, a refused Codex and Workflow-session caller, and a
//! dangerous `Bash` call: a safe one runs without a question where the fence is on, a dangerous
//! one becomes a question in the desktop chat that the test allows once and denies once. Pi and OpenCode run too, and
//! a session started from an agent's turn nests under that turn's span.
//! Writes the results to `$CARGO_TARGET_TMPDIR/coding_agent_runs.json`.
use crate::support;
use crate::support::signed::serve;

use std::{
    path::Path,
    time::{Duration, Instant},
};

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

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

/// Posts one coding session as `caller` (the operator when none), answers any question with
/// `decision`, and returns the HTTP status, the response body and the questions asked.
async fn session(
    base: &str,
    body: Value,
    caller: Option<Value>,
    decision: &str,
) -> (u16, Value, Vec<Value>) {
    let client = reqwest::Client::new();
    let mut request = client
        .post(format!("{base}/api/coding-sessions"))
        .json(&body);
    if let Some(caller) = caller {
        request = request.header("x-rushdino-caller", caller.to_string());
    }
    let call = tokio::spawn(request.send());
    let mut questions: Vec<Value> = Vec::new();
    let response = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if call.is_finished() {
                return call.await.expect("join").expect("coding session response");
            }
            let pending: Value = client
                .get(format!("{base}/api/input-requests"))
                .send()
                .await
                .expect("list questions")
                .json()
                .await
                .expect("questions json");
            for question in pending["items"].as_array().cloned().unwrap_or_default() {
                let id = question["requestId"].as_str().unwrap_or_default();
                if questions.iter().any(|seen| seen["requestId"] == id) {
                    continue;
                }
                let answered = client
                    .post(format!("{base}/api/input-requests/{id}"))
                    .json(&json!({"status": "submitted", "values": {"decision": decision}}))
                    .send()
                    .await
                    .expect("answer the question");
                assert!(answered.status().is_success(), "{answered:?}");
                questions.push(question);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("coding session within timeout");
    let status = response.status().as_u16();
    (status, response.json().await.expect("json body"), questions)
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
async fn coding_sessions_run_claude_code_pi_and_opencode_as_the_caller() {
    let home = tempfile::tempdir().expect("home");
    let bin = tempfile::tempdir().expect("bin");
    let first_dir = tempfile::tempdir().expect("first workdir");
    let resumed_dir = tempfile::tempdir().expect("resumed workdir");
    let hang_dir = tempfile::tempdir().expect("hang workdir");
    support::fake_cli::install(bin.path(), "claude", FAKE_CLAUDE);
    support::fake_cli::install(bin.path(), "pi", FAKE_PI);
    support::fake_cli::install(bin.path(), "opencode", FAKE_OPENCODE);

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "coding-mock".to_owned(),
        name: "coding-mock".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        base_url: Some("http://127.0.0.1:9".to_owned()),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "coding-mock".to_owned(),
        model: "mock".to_owned(),
    });
    config.coding_agents.bin_dirs = vec![bin.path().to_path_buf()];
    let app = support::build_test_app(home.path(), config, CredentialsConfig::default()).await;
    let base = serve(app).await;

    let run = |dir: &Path, task: &str| json!({"agent": "claude-code", "task": task, "dir": dir.display().to_string()});
    let main = json!({"actor": "main", "conversation": "desktop"});

    // Without the fence every shell call that is not plainly read-only asks (ADR 0018).
    let unfenced = usize::from(!rushdino_agent::seatbelt::available());
    let (status, first, questions) = session(
        &base,
        run(first_dir.path(), "print 42"),
        Some(main.clone()),
        "allow",
    )
    .await;
    assert_eq!(status, 200, "{first}");
    assert_eq!(questions.len(), unfenced, "{questions:?}");
    assert_eq!(read(first_dir.path(), "ran.txt").trim(), "ran");
    assert_eq!(first["agent"], "claude-code");
    assert_eq!(first["sessionId"], "fake-session-1");
    assert_eq!(first["status"], "succeeded");
    assert_eq!(first["activity"], json!(["Bash: python3 -c print(42)"]));
    assert_eq!(first["result"], "Command ran: 42");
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
    let first_span = coding_agent_spans(&base, 1).await.remove(0);

    // A session started from an agent's turn nests under that turn's span.
    let mut resumed_run = run(resumed_dir.path(), "print 42 again");
    resumed_run["resumeSessionId"] = json!("fake-session-1");
    let mut nested = main.clone();
    nested["trace"] = first_span["traceId"].clone();
    nested["span"] = first_span["spanId"].clone();
    let (status, resumed, _) = session(&base, resumed_run, Some(nested), "allow").await;
    assert_eq!(status, 200, "{resumed}");
    assert_eq!(read(resumed_dir.path(), "ran.txt").trim(), "ran");
    assert_eq!(resumed["result"], "Command ran: 42");
    let args = read(resumed_dir.path(), "args.txt");
    assert!(args.contains("--resume fake-session-1"), "{args}");

    let mut hang = run(hang_dir.path(), "HANG");
    hang["timeoutSecs"] = json!(2);
    let started = Instant::now();
    let (status, timed_out, _) = session(&base, hang, None, "allow").await;
    assert_eq!(status, 200, "{timed_out}");
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(timed_out["status"], "failed", "{timed_out}");
    assert!(
        timed_out["result"]
            .as_str()
            .is_some_and(|text| text.contains("timed out after 2s")),
        "{timed_out}"
    );
    let orphan = read(hang_dir.path(), "child.pid");
    assert!(
        !orphan.trim().is_empty(),
        "fake agent never started its child"
    );
    assert!(
        !running(orphan.trim()),
        "background child {orphan} outlived the run"
    );

    let mut fenced = Value::Null;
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
        (_, fenced, _) = session(&base, run(fence_dir.path(), "FENCE"), None, "allow").await;
        assert_eq!(fenced["result"], "outside write: no", "{fenced}");
        assert!(
            !outside.join("leak.txt").exists(),
            "the coding agent wrote outside its project directory"
        );
    }

    let (status, refused, _) =
        session(&base, run(Path::new("/"), "edit everything"), None, "allow").await;
    assert_eq!(status, 400, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|text| text.contains("coding agent cwd is not allowed: /")),
        "{refused}"
    );

    let codex_dir = tempfile::tempdir().expect("codex workdir");
    let mut codex = run(codex_dir.path(), "use codex");
    codex["agent"] = json!("codex");
    let (status, codex, _) = session(&base, codex, None, "allow").await;
    assert_eq!(status, 400, "{codex}");
    assert!(
        codex["error"]
            .as_str()
            .is_some_and(|text| text.contains("'codex' cannot run sessions")),
        "{codex}"
    );

    let workflow_session =
        json!({"actor": "ankylo", "conversation": "workflow-session-a1", "depth": 1});
    let (status, from_workflow, _) = session(
        &base,
        run(codex_dir.path(), "from a workflow session"),
        Some(workflow_session),
        "allow",
    )
    .await;
    assert_eq!(status, 400, "{from_workflow}");
    assert!(!codex_dir.path().join("args.txt").exists());

    let allowed_dir = tempfile::tempdir().expect("allowed workdir");
    let (_, allowed, questions) = session(
        &base,
        run(allowed_dir.path(), "DANGER then allow"),
        Some(main.clone()),
        "allow",
    )
    .await;
    assert_eq!(questions.len(), 1, "{questions:?}");
    assert_eq!(questions[0]["conversationId"], "desktop");
    let spec = &questions[0]["payload"]["spec"];
    assert_eq!(spec["title"], "Main wants to run a risky command", "{spec}");
    assert!(
        spec["description"].as_str().is_some_and(|text| {
            text.starts_with("rm -rf build-output") && text.contains("it deletes files recursively")
        }),
        "{spec}"
    );
    assert_eq!(read(allowed_dir.path(), "ran.txt").trim(), "ran");
    assert_eq!(allowed["result"], "Command ran: 42", "{allowed}");

    let denied_dir = tempfile::tempdir().expect("denied workdir");
    let (_, denied, questions) = session(
        &base,
        run(denied_dir.path(), "DANGER then deny"),
        Some(main.clone()),
        "deny",
    )
    .await;
    assert_eq!(questions.len(), 1, "{questions:?}");
    assert!(!denied_dir.path().join("ran.txt").exists());
    assert_eq!(denied["result"], "The command was denied.", "{denied}");

    let fenced_runs = usize::from(rushdino_agent::seatbelt::available());
    let spans = coding_agent_spans(&base, 7 + fenced_runs).await;
    let by_prompt = |prompt: &str| {
        spans
            .iter()
            .find(|span| span["inputExcerpt"] == prompt)
            .unwrap_or_else(|| panic!("coding_agent_run for {prompt:?}: {spans:?}"))
    };
    let approved_span = by_prompt("print 42");
    assert_eq!(approved_span["status"], "ok", "{approved_span}");
    assert_eq!(approved_span["name"], "claude-code");
    let resumed_span = by_prompt("print 42 again");
    assert_eq!(resumed_span["traceId"], first_span["traceId"]);
    assert_eq!(resumed_span["parentSpanId"], first_span["spanId"]);
    // Verifies the production route -> domain -> broker -> adapter -> trace API binding.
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
    let (status, pi_result, pi_questions) = session(
        &base,
        json!({"agent": "pi", "task": "inspect with Pi", "dir": pi_dir.path()}),
        None,
        "allow",
    )
    .await;
    assert_eq!(status, 200, "{pi_result}");
    assert!(pi_questions.is_empty());
    assert_eq!(pi_result["agent"], "pi");
    assert_eq!(pi_result["status"], "succeeded");
    assert_eq!(pi_result["result"], "Pi inspected the project");
    assert!(
        home.path().join("coding_agents/pi").is_dir(),
        "Pi state must use the configured disposable runtime home"
    );
    let opencode_dir = tempfile::tempdir().unwrap();
    let (status, opencode_result, opencode_questions) = session(
        &base,
        json!({"agent": "opencode", "task": "inspect with OpenCode", "dir": opencode_dir.path()}),
        None,
        "allow",
    )
    .await;
    assert_eq!(status, 200, "{opencode_result}");
    assert!(opencode_questions.is_empty());
    assert_eq!(opencode_result["agent"], "opencode");
    assert_eq!(opencode_result["sessionId"], "ses_integration");
    assert_eq!(opencode_result["status"], "succeeded");
    assert_eq!(opencode_result["activity"], json!(["read: README.md"]));
    assert_eq!(opencode_result["result"], "OpenCode inspected the project");
    let all_spans = coding_agent_spans(&base, 9 + fenced_runs).await;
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
        "fenced": fenced,
        "refused": refused,
        "codex": codex,
        "spans": spans,
        "pi": pi_result,
        "opencode": opencode_result,
        "all_spans": all_spans,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("coding_agent_runs.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap()).expect("artifact");
}

/// `coding_agent_run` spans of desktop traces, whether a trace's root or nested in one.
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
