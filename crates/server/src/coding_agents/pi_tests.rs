use super::*;

use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use rushdino_agent::{
    coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink},
    system_broker::ToolPermission,
    CodingAgentTask,
};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

#[derive(Default)]
struct CaptureSink(Mutex<Vec<CodingAgentEvent>>);

impl CodingAgentEventSink for CaptureSink {
    fn record(&self, event: CodingAgentEvent) {
        self.0.lock().unwrap().push(event);
    }
}

struct AllowPermission(Mutex<Vec<(String, Value)>>);

#[async_trait]
impl ToolPermission for AllowPermission {
    async fn decide(&self, tool: &str, input: &Value) -> std::result::Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .push((tool.to_owned(), input.clone()));
        Ok(())
    }
}

fn task(cwd: &Path, events: Option<Arc<dyn CodingAgentEventSink>>) -> CodingAgentTask {
    CodingAgentTask {
        agent: "pi".to_owned(),
        prompt: "Inspect this project".to_owned(),
        cwd: cwd.to_path_buf(),
        resume_session_id: None,
        timeout_secs: 5,
        session_id: None,
        conversation_id: None,
        run_id: None,
        permission: None,
        events,
        env: Vec::new(),
    }
}

fn fake_pi(dir: &Path, source: &str) -> PathBuf {
    let binary = dir.join("pi");
    std::fs::write(&binary, source).expect("write fake Pi CLI");
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))
        .expect("make fake Pi executable");
    binary
}

fn read(path: &Path, name: &str) -> String {
    std::fs::read_to_string(path.join(name)).unwrap_or_default()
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
async fn rpc_waits_for_settlement_and_preserves_tool_lifecycle_and_permission() {
    let cwd = tempfile::tempdir().expect("project directory");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        r##"#!/bin/sh
printf '%s\n' "$@" > pi-args.txt
previous=""
for arg in "$@"; do
  if [ "$previous" = "--extension" ] && [ -f "$arg" ]; then touch observer-loaded; fi
  previous="$arg"
done
read -r state
printf '%s\n' '{"id":"rushdino-state","type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-session-1"}}'
read -r observer
printf '%s\n' '{"id":"rushdino-observer","type":"response","command":"get_commands","success":true,"data":{"commands":[{"name":"rushdino-permission-bridge-ready","source":"extension"}]}}'
read -r prompt
printf '%s\n' '{"id":"rushdino-prompt","type":"response","command":"prompt","success":true,"data":{"disposition":"started"}}'
printf '%s\n' '{"type":"extension_ui_request","id":"permission-1","method":"confirm","title":"RushDino tool permission","message":"RUSHDINO_TOOL_PERMISSION:{\"toolName\":\"read\",\"input\":{\"path\":\"file.txt\"}}"}'
read -r permission
printf '%s\n' "$permission" > permission-response.json
case "$permission" in
  *'"confirmed":true'*)
    printf '%s\n' '{"type":"tool_execution_start","toolCallId":"tool-1","toolName":"read","args":{"path":"file.txt"}}'
    printf '%s\n' '{"type":"tool_execution_end","toolCallId":"tool-1","toolName":"read","result":{"content":[]},"isError":false}'
    printf '%s\n' '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"finished after settlement"}]}}'
    printf '%s\n' '{"type":"agent_settled","aborted":false}'
    ;;
  *)
    printf '%s\n' '{"type":"agent_settled","aborted":true}'
    ;;
esac
cat >/dev/null
"##,
    );
    let sink = Arc::new(CaptureSink::default());
    let permission = Arc::new(AllowPermission(Mutex::new(Vec::new())));
    let mut run_task = task(cwd.path(), Some(sink.clone()));
    run_task.permission = Some(permission.clone());

    let result = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &run_task,
        cwd.path(),
    )
    .await
    .expect("Pi RPC run");

    assert!(!result.is_error, "{}", result.result);
    assert_eq!(result.agent_session_id.as_deref(), Some("pi-session-1"));
    assert_eq!(result.result, "finished after settlement");
    assert!(result.activity.iter().any(|line| line.contains("read")));
    assert_eq!(
        permission.0.lock().unwrap().as_slice(),
        &[("read".to_owned(), json!({"path": "file.txt"}))]
    );
    let events = sink.0.lock().unwrap();
    assert!(events
        .iter()
        .any(|event| event.kind == CodingAgentEventKind::Coverage));
    let start = events
        .iter()
        .find(|event| event.kind == CodingAgentEventKind::ToolStarted)
        .expect("tool start event");
    let end = events
        .iter()
        .find(|event| event.kind == CodingAgentEventKind::ToolFinished)
        .expect("tool finish event");
    assert_eq!(start.tool_call_id.as_deref(), Some("tool-1"));
    assert_eq!(start.session_id.as_deref(), Some("pi-session-1"));
    assert_eq!(start.parent_tool_call_id, None);
    assert_eq!(end.tool_call_id.as_deref(), Some("tool-1"));
    assert_eq!(end.is_error, Some(false));
    drop(events);

    let args: Vec<_> = read(cwd.path(), "pi-args.txt")
        .lines()
        .map(str::to_owned)
        .collect();
    for expected in [
        "--mode",
        "rpc",
        "--no-extensions",
        "--no-skills",
        "--no-prompt-templates",
        "--no-session",
    ] {
        assert!(
            args.iter().any(|arg| arg == expected),
            "{expected:?}: {args:?}"
        );
    }
    let extension_index = args
        .iter()
        .position(|arg| arg == "--extension")
        .expect("explicit bundled observer");
    let extension = Path::new(&args[extension_index + 1]);
    assert_eq!(
        extension.file_name().and_then(|name| name.to_str()),
        Some("observer.ts")
    );
    assert!(cwd.path().join("observer-loaded").is_file());
    assert!(
        !extension.exists(),
        "temporary observer should be cleaned up"
    );
    assert!(!read(cwd.path(), "permission-response.json").contains("cancelled"));
}

#[tokio::test]
async fn unknown_rpc_dialog_requests_are_cancelled() {
    let cwd = tempfile::tempdir().expect("project directory");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        r##"#!/bin/sh
read -r state
printf '%s\n' '{"id":"rushdino-state","type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-session-1"}}'
read -r observer
printf '%s\n' '{"id":"rushdino-observer","type":"response","command":"get_commands","success":true,"data":{"commands":[{"name":"rushdino-permission-bridge-ready","source":"extension"}]}}'
read -r prompt
printf '%s\n' '{"id":"rushdino-prompt","type":"response","command":"prompt","success":true,"data":{"disposition":"started"}}'
printf '%s\n' '{"type":"extension_ui_request","id":"unknown-1","method":"select","title":"Unexpected dialog","options":["Allow","Deny"]}'
read -r decision
printf '%s\n' "$decision" > ui-response.json
printf '%s\n' '{"type":"agent_settled","aborted":true}'
cat >/dev/null
"##,
    );
    let permission = Arc::new(AllowPermission(Mutex::new(Vec::new())));
    let mut run_task = task(cwd.path(), None);
    run_task.permission = Some(permission.clone());

    let result = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &run_task,
        cwd.path(),
    )
    .await
    .expect("Pi RPC run");

    assert!(result.is_error);
    let response = read(cwd.path(), "ui-response.json");
    assert!(response.contains("\"cancelled\":true"), "{response}");
    assert!(!response.contains("\"confirmed\":true"), "{response}");
    assert!(permission.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn permission_guard_fails_closed_when_observer_is_missing() {
    let cwd = tempfile::tempdir().expect("project directory");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        r##"#!/bin/sh
read -r state
printf '%s\n' '{"id":"rushdino-state","type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-session-1"}}'
read -r observer
printf '%s\n' "$observer" > observer-request.json
printf '%s\n' '{"id":"rushdino-observer","type":"response","command":"get_commands","success":true,"data":{"commands":[]}}'
"##,
    );
    let mut run_task = task(cwd.path(), None);
    run_task.permission = Some(Arc::new(AllowPermission(Mutex::new(Vec::new()))));

    let error = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &run_task,
        cwd.path(),
    )
    .await
    .expect_err("Pi must not run without the permission observer");

    assert!(matches!(error, AppError::Agent(message) if message.contains("observer did not load")));
    assert!(read(cwd.path(), "observer-request.json").contains("get_commands"));
}

#[tokio::test]
async fn permission_guard_fails_closed_on_extension_error() {
    let cwd = tempfile::tempdir().expect("project directory");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        r##"#!/bin/sh
read -r state
printf '%s\n' '{"id":"rushdino-state","type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-session-1"}}'
read -r observer
printf '%s\n' '{"type":"extension_error","extensionPath":"observer.ts","error":"load failed"}'
"##,
    );
    let mut run_task = task(cwd.path(), None);
    run_task.permission = Some(Arc::new(AllowPermission(Mutex::new(Vec::new()))));

    let error = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &run_task,
        cwd.path(),
    )
    .await
    .expect_err("Pi extension errors must stop guarded runs");

    assert!(
        matches!(error, AppError::Agent(message) if message.contains("observer reported an error"))
    );
}

#[tokio::test]
async fn assistant_error_message_survives_non_aborted_settlement() {
    let cwd = tempfile::tempdir().expect("project directory");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        r##"#!/bin/sh
read -r state
printf '%s\n' '{"id":"rushdino-state","type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-session-1"}}'
read -r prompt
printf '%s\n' '{"id":"rushdino-prompt","type":"response","command":"prompt","success":true,"data":{"disposition":"started"}}'
printf '%s\n' '{"type":"message_end","message":{"role":"assistant","stopReason":"error","content":[{"type":"text","text":"provider failed"}]}}'
printf '%s\n' '{"type":"agent_settled","aborted":false}'
cat >/dev/null
"##,
    );

    let run_task = task(cwd.path(), None);
    let result = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &run_task,
        cwd.path(),
    )
    .await
    .expect("Pi RPC run");

    assert!(result.is_error);
    assert_eq!(result.result, "provider failed");
}

#[tokio::test]
async fn invalid_resume_values_are_rejected_before_starting_pi() {
    let cwd = tempfile::tempdir().expect("project directory");
    let marker = cwd.path().join("started");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    let mut run_task = task(cwd.path(), None);
    run_task.session_id = Some("app-session".to_owned());
    run_task.resume_session_id = Some("../../outside/session.jsonl".to_owned());

    let error = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &run_task,
        cwd.path(),
    )
    .await
    .expect_err("path resume must be rejected");

    assert!(matches!(error, AppError::Validation(message) if message.contains("Pi session id")));
    assert!(!marker.exists());
}

#[test]
fn pi_session_storage_is_scoped_beneath_the_application_home() {
    let home = tempfile::tempdir().expect("application home");
    let first = prepare_session_directory(home.path(), "chat-session-1").expect("session dir");
    let second = prepare_session_directory(home.path(), "chat-session-2").expect("session dir");

    assert!(first.starts_with(home.path().canonicalize().unwrap()));
    assert_ne!(first, second);
    assert!(first.ends_with("sessions"));
}

#[test]
fn resume_requires_a_matching_session_header_inside_the_scoped_directory() {
    let home = tempfile::tempdir().expect("application home");
    let project = tempfile::tempdir().expect("project directory");
    let session_dir =
        prepare_session_directory(home.path(), "chat-session-1").expect("session dir");
    let project_dir = session_dir.join("--project--");
    std::fs::create_dir(&project_dir).expect("Pi project session folder");
    let session_file = project_dir.join("20261014T010203Z_pi-session-1.jsonl");
    let cwd = project.path().canonicalize().unwrap();
    let cwd = cwd.display().to_string();
    std::fs::write(
        &session_file,
        format!(
            "{{\"type\":\"session\",\"id\":\"pi-session-1\",\"cwd\":{}}}\n",
            json!(cwd)
        ),
    )
    .expect("Pi session header");

    assert!(session_file_exists(&session_dir, "pi-session-1", project.path()).unwrap());
    assert!(!session_file_exists(&session_dir, "another-session", project.path()).unwrap());
    std::fs::write(
        &session_file,
        format!(
            "{{\"type\":\"session\",\"id\":\"pi-session-1\",\"cwd\":{}}}\n",
            json!(home.path().canonicalize().unwrap().display().to_string())
        ),
    )
    .expect("mismatched Pi session header");
    assert!(!session_file_exists(&session_dir, "pi-session-1", project.path()).unwrap());
}

#[tokio::test]
async fn detect_reports_pi_cli_and_auth_presence() {
    use super::super::{CodingAgentProbe, CodingAgentState};

    let home = tempfile::tempdir().expect("home");
    let bin = tempfile::tempdir().expect("bin");
    fake_pi(bin.path(), "#!/bin/sh\nprintf 'Pi test version\\n'\n");
    let auth = home.path().join(".pi/agent/auth.json");
    std::fs::create_dir_all(auth.parent().unwrap()).expect("Pi config directory");
    std::fs::write(&auth, "{}").expect("auth marker");
    let probe = CodingAgentProbe {
        home: home.path().to_path_buf(),
        search_dirs: vec![bin.path().to_path_buf()],
        keychain: false,
    };

    let agents = probe.detect().await;
    let pi = agents
        .iter()
        .find(|agent| agent.id == "pi")
        .expect("Pi status");

    assert_eq!(pi.status, CodingAgentState::Connected);
    assert_eq!(pi.version.as_deref(), Some("Pi test version"));
    assert_eq!(
        pi.path.as_deref(),
        Some(bin.path().join("pi").to_str().unwrap())
    );
}

#[tokio::test]
async fn timeout_kills_the_pi_process_group() {
    let cwd = tempfile::tempdir().expect("project directory");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        r##"#!/bin/sh
read -r state
printf '%s\n' '{"id":"rushdino-state","type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-session-1"}}'
read -r prompt
sleep 60 &
echo $! > child.pid
sleep 60
"##,
    );
    let mut run_task = task(cwd.path(), None);
    run_task.timeout_secs = 3;

    let result = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &run_task,
        cwd.path(),
    )
    .await
    .expect("timeout returns an error outcome");

    assert!(result.is_error);
    assert!(
        result.result.contains("timed out after 3s"),
        "{}",
        result.result
    );
    let child_pid = read(cwd.path(), "child.pid");
    assert!(!child_pid.trim().is_empty(), "fake Pi child never started");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !running(child_pid.trim()),
        "Pi child {child_pid} outlived timeout"
    );
}

#[tokio::test]
async fn cancelling_the_adapter_future_kills_the_pi_process_group() -> Result<()> {
    let cwd = tempfile::tempdir().expect("project directory");
    let bin = tempfile::tempdir().expect("binary directory");
    let binary = fake_pi(
        bin.path(),
        r##"#!/bin/sh
read -r state
printf '%s\n' '{"id":"rushdino-state","type":"response","command":"get_state","success":true,"data":{"sessionId":"pi-session-1"}}'
read -r prompt
sleep 60 &
echo $! > child.pid
sleep 60
"##,
    );
    let child_file = cwd.path().join("child.pid");
    let run_task = task(cwd.path(), None);
    let binary_path = binary.clone();
    let cwd_path = cwd.path().to_path_buf();
    let child_path = std::env::var_os("PATH").unwrap_or_default();
    let handle = tokio::spawn(async move {
        run(&binary_path, child_path, &cwd_path, &run_task, &cwd_path).await
    });

    let deadline = Instant::now() + Duration::from_secs(3);
    while !child_file.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let child_pid = std::fs::read_to_string(&child_file).expect("fake Pi child pid");
    handle.abort();
    let _ = handle.await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert!(
        !running(child_pid.trim()),
        "Pi child {child_pid} outlived cancellation"
    );
    Ok(())
}
