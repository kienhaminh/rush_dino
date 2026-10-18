use std::{
    path::{Path, PathBuf},
    process::Command as StdCommand,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rushdino_agent::{
    coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink},
    CodingAgentTask,
};
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::run;

#[derive(Default)]
struct RecordingSink {
    events: Mutex<Vec<CodingAgentEvent>>,
    changed: Notify,
}

impl RecordingSink {
    fn snapshot(&self) -> Vec<CodingAgentEvent> {
        self.events.lock().expect("event lock").clone()
    }

    async fn wait_for_len(&self, len: usize) {
        loop {
            let notified = self.changed.notified();
            if self.events.lock().expect("event lock").len() >= len {
                return;
            }
            notified.await;
        }
    }
}

impl CodingAgentEventSink for RecordingSink {
    fn record(&self, event: CodingAgentEvent) {
        self.events.lock().expect("event lock").push(event);
        self.changed.notify_one();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn streams_nested_tool_events_and_marks_malformed_coverage() {
    let cwd = tempfile::tempdir().expect("workdir");
    let lines = [
        "{\"type\":\"assistant\",\"session_id\":\"fake-session\",\"uuid\":\"bad-uuid\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"SECRET_MALFORMED_RAW_CONTENT\"}]".to_owned(),
        json!({
            "type": "assistant",
            "session_id": "fake-session",
            "uuid": "message-parent",
            "parent_tool_use_id": Value::Null,
            "message": {"content": [
                {"type": "thinking", "thinking": "SECRET_THINKING"},
                {"type": "tool_use", "id": "call-agent", "name": "Agent", "input": {"description": "inspect"}}
            ]}
        })
        .to_string(),
        json!({
            "type": "assistant",
            "session_id": "fake-session",
            "uuid": "message-child",
            "parent_tool_use_id": "call-agent",
            "message": {"content": [
                {"type": "tool_use", "id": "call-bash", "name": "Bash", "input": {"command": "pwd"}}
            ]}
        })
        .to_string(),
        json!({
            "type": "user",
            "session_id": "fake-session",
            "uuid": "message-child-result",
            "parent_tool_use_id": "call-agent",
            "message": {"content": [
                {"type": "tool_result", "tool_use_id": "call-bash", "content": format!("pwd output {}", "x".repeat(1_200)), "is_error": false}
            ]}
        })
        .to_string(),
        json!({
            "type": "user",
            "session_id": "fake-session",
            "uuid": "message-parent-result",
            "parent_tool_use_id": Value::Null,
            "message": {"content": [
                {"type": "tool_result", "tool_use_id": "call-agent", "content": "agent output", "is_error": false}
            ]}
        })
        .to_string(),
        json!({"type": "result", "session_id": "fake-session", "subtype": "success", "is_error": false, "result": "completed"}).to_string(),
    ];
    let events_file = cwd.path().join("events.jsonl");
    std::fs::write(&events_file, lines.join("\n")).expect("write stream");

    let binary = write_fake_cli(
        cwd.path(),
        &format!(
            "#!/bin/sh\nhead -n 3 '{}'\nwhile [ ! -f release ]; do sleep 0.02; done\ntail -n +4 '{}'\n",
            events_file.display(),
            events_file.display(),
        ),
    );
    let recorder = Arc::new(RecordingSink::default());
    let sink: Arc<dyn CodingAgentEventSink> = recorder.clone();
    let task = task(cwd.path(), Some(sink), 5);
    let binary_for_run = binary.clone();
    let cwd_for_run = cwd.path().to_path_buf();
    let child_path = std::env::var_os("PATH").unwrap_or_default();
    let run =
        tokio::spawn(async move { run(&binary_for_run, child_path, &cwd_for_run, &task).await });

    tokio::time::timeout(Duration::from_secs(3), recorder.wait_for_len(3))
        .await
        .expect("tool events should stream before the CLI completes");
    assert!(
        !run.is_finished(),
        "CLI should still be waiting to emit results"
    );
    std::fs::write(cwd.path().join("release"), "").unwrap();

    let outcome = run.await.expect("runner task").expect("Claude run");
    assert_eq!(outcome.agent_session_id.as_deref(), Some("fake-session"));
    assert!(!outcome.is_error);
    assert_eq!(outcome.result, "completed");
    assert_eq!(outcome.activity, ["Agent", "Bash: pwd"]);

    let events = recorder
        .snapshot()
        .into_iter()
        .filter(|event| {
            !event
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("\"observer\":\"claude-hook\""))
        })
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 5, "{events:?}");
    assert_eq!(events[0].kind, CodingAgentEventKind::Coverage);
    let malformed_detail = events[0].detail.as_deref().unwrap_or_default();
    assert!(malformed_detail.contains("partial"), "{malformed_detail:?}");
    assert!(!malformed_detail.contains("SECRET_MALFORMED_RAW_CONTENT"));
    assert_eq!(events[1].kind, CodingAgentEventKind::SubagentStarted);
    assert_eq!(events[1].session_id.as_deref(), Some("fake-session"));
    assert_eq!(events[1].tool_call_id.as_deref(), Some("call-agent"));
    assert_eq!(events[1].parent_tool_call_id, None);
    assert_eq!(events[1].name.as_deref(), Some("Agent"));
    assert_eq!(events[1].detail.as_deref(), Some("inspect"));
    assert_eq!(
        events[1].source_id.as_deref(),
        Some("message-parent:call-agent:subagent_started")
    );
    assert_eq!(events[2].kind, CodingAgentEventKind::ToolStarted);
    assert_eq!(events[2].parent_tool_call_id.as_deref(), Some("call-agent"));
    assert_eq!(
        events[2].source_id.as_deref(),
        Some("message-child:call-bash:tool_started")
    );
    assert_eq!(events[3].kind, CodingAgentEventKind::ToolFinished);
    assert_eq!(events[3].tool_call_id.as_deref(), Some("call-bash"));
    assert_eq!(events[3].parent_tool_call_id.as_deref(), Some("call-agent"));
    assert_eq!(events[3].is_error, Some(false));
    let result_detail = events[3].detail.as_deref().expect("tool result excerpt");
    assert!(result_detail.starts_with("pwd output"));
    assert!(result_detail.ends_with(" …(truncated)"));
    assert!(result_detail.chars().count() <= 820);
    assert_eq!(
        events[3].source_id.as_deref(),
        Some("message-child-result:call-bash:tool_finished")
    );
    assert_eq!(events[4].kind, CodingAgentEventKind::SubagentFinished);
    assert_eq!(events[4].tool_call_id.as_deref(), Some("call-agent"));
    assert_eq!(events[4].detail.as_deref(), Some("agent output"));
    assert!(events.iter().all(|event| {
        !event
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("SECRET_THINKING")
    }));
}

#[cfg(unix)]
#[tokio::test]
async fn result_message_does_not_hide_a_failed_cli_exit() {
    let cwd = tempfile::tempdir().expect("workdir");
    let events_file = cwd.path().join("events.jsonl");
    std::fs::write(
        &events_file,
        json!({"type": "result", "session_id": "failed-session", "subtype": "success", "is_error": false, "result": "completed"}).to_string(),
    )
    .expect("write stream");
    let binary = write_fake_cli(
        cwd.path(),
        &format!("#!/bin/sh\ncat '{}'\nexit 23\n", events_file.display(),),
    );

    let outcome = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &task(cwd.path(), None, 5),
    )
    .await
    .expect("run should return the agent outcome");

    assert!(outcome.is_error);
}

#[cfg(unix)]
#[tokio::test]
async fn timeout_after_result_kills_the_cli_process_group() {
    let cwd = tempfile::tempdir().expect("workdir");
    let child_pid_file = cwd.path().join("child.pid");
    let binary = write_fake_cli(
        cwd.path(),
        &format!(
            "#!/bin/sh\n(sleep 30) &\necho $! > '{}'\nprintf '%s\\n' '{}'\nwait\n",
            child_pid_file.display(),
            json!({"type": "result", "session_id": "hanging-session", "subtype": "success", "is_error": false, "result": "completed"}),
        ),
    );

    let started = Instant::now();
    let outcome = run(
        &binary,
        std::env::var_os("PATH").unwrap_or_default(),
        cwd.path(),
        &task(cwd.path(), None, 3),
    )
    .await
    .expect("timeout is returned as an error outcome");

    assert!(outcome.is_error);
    assert!(outcome.result.contains("timed out"), "{}", outcome.result);
    assert!(started.elapsed() < Duration::from_secs(8));
    let child_pid = std::fs::read_to_string(child_pid_file).expect("child pid");
    assert!(
        !process_is_running(child_pid.trim()),
        "child {child_pid} outlived the run"
    );
}

fn task(
    cwd: &Path,
    events: Option<Arc<dyn CodingAgentEventSink>>,
    timeout_secs: u64,
) -> CodingAgentTask {
    CodingAgentTask {
        agent: "claude-code".to_owned(),
        prompt: "test prompt".to_owned(),
        cwd: cwd.to_path_buf(),
        resume_session_id: None,
        timeout_secs,
        session_id: None,
        conversation_id: None,
        run_id: None,
        permission: None,
        events,
        env: Vec::new(),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn run_installs_and_collects_its_own_hooks_before_completion() {
    let cwd = tempfile::tempdir().unwrap();
    let binary = write_fake_cli(
        cwd.path(),
        r#"#!/usr/bin/env python3
import json, os, subprocess, sys, time
settings = json.loads(sys.argv[sys.argv.index('--settings') + 1])
command = settings['hooks']['TaskCreated'][0]['hooks'][0]['command']
subprocess.run(command, shell=True, input=json.dumps({'hook_event_name':'TaskCreated','session_id':'hook-session','task_id':'task-1','task_subject':'DO_NOT_PERSIST'}), text=True, check=True)
while not os.path.exists('release'):
    time.sleep(0.02)
print(json.dumps({'type':'result','subtype':'success','is_error':False,'result':'done'}), flush=True)
sys.stdin.read()
"#,
    );
    let recorder = Arc::new(RecordingSink::default());
    let task = task(cwd.path(), Some(recorder.clone()), 10);
    let directory = cwd.path().to_path_buf();
    let run = tokio::spawn(async move {
        run(
            &binary,
            std::env::var_os("PATH").unwrap_or_default(),
            &directory,
            &task,
        )
        .await
    });
    let event = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(event) = recorder
                .snapshot()
                .into_iter()
                .find(|e| e.kind == CodingAgentEventKind::WorkItem)
            {
                break event;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("hook event arrives while CLI is still running");
    assert!(!run.is_finished());
    assert_eq!(event.session_id.as_deref(), Some("hook-session"));
    assert!(event.detail.as_deref().unwrap().contains("task-1"));
    assert!(!event.detail.as_deref().unwrap().contains("DO_NOT_PERSIST"));
    std::fs::write(cwd.path().join("release"), "").unwrap();
    assert!(!run.await.unwrap().unwrap().is_error);
}

#[cfg(unix)]
fn write_fake_cli(cwd: &Path, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let binary = cwd.join("claude");
    std::fs::write(&binary, script).expect("write fake CLI");
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))
        .expect("make fake CLI executable");
    binary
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
