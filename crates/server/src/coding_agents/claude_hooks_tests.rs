use std::{
    io::Write,
    process::{Command, Stdio},
    sync::Mutex,
};

use rushdino_agent::coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink};
use serde_json::{json, Value};

use super::HookSession;

#[derive(Default)]
struct Events(Mutex<Vec<CodingAgentEvent>>);

impl CodingAgentEventSink for Events {
    fn record(&self, event: CodingAgentEvent) {
        self.0.lock().unwrap().push(event);
    }
}

fn hook_command(session: &HookSession, hook_name: &str) -> String {
    session
        .settings_json()
        .pointer(&format!("/hooks/{hook_name}/0/hooks/0/command"))
        .and_then(Value::as_str)
        .expect("hook command is configured")
        .to_owned()
}

fn invoke(session: &HookSession, cwd: &std::path::Path, input: &[u8]) {
    invoke_named(session, cwd, "SubagentStart", input);
}

fn invoke_named(session: &HookSession, cwd: &std::path::Path, hook_name: &str, input: &[u8]) {
    let command_line = hook_command(session, hook_name);
    let mut child = Command::new("sh")
        .args(["-c", command_line.as_str()])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("hook shell starts");
    child
        .stdin
        .take()
        .expect("hook stdin")
        .write_all(input)
        .expect("write hook input");
    let output = child.wait_with_output().expect("hook exits");
    assert!(
        output.status.success(),
        "observer hooks must not block agent tools; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn captures_subagent_metadata_without_persisting_hook_payload() {
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut session = HookSession::new_in(cwd.path(), root.path()).unwrap();
    let directory = session.tempdir.path().to_path_buf();
    let sink = Events::default();

    invoke(
        &session,
        cwd.path(),
        br#"{"hook_event_name":"SubagentStart","session_id":"sess-1","agent_id":"agent-2","agent_type":"Explore","transcript_path":"/private/transcript","tool_input":{"prompt":"secret prompt"}}"#,
    );
    session.drain(&sink);

    let events = sink.0.lock().unwrap();
    let event = events
        .iter()
        .find(|event| {
            event.kind == CodingAgentEventKind::WorkItem
                && event
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("SubagentStart"))
        })
        .expect("subagent start is captured");
    assert_eq!(event.session_id.as_deref(), Some("sess-1"));
    assert_eq!(event.tool_call_id, None, "agent IDs are not tool-call IDs");
    assert_eq!(event.name.as_deref(), Some("Explore"));
    assert_eq!(event.source_id, None);
    assert!(event
        .detail
        .as_deref()
        .unwrap()
        .contains("\"observer\":\"claude-hook\""));
    let encoded = serde_json::to_string(event).unwrap();
    assert!(encoded.contains("agent-2"));
    assert!(!encoded.contains("private/transcript"));
    assert!(!encoded.contains("secret prompt"));
    assert!(events.iter().any(|event| {
        event.kind == CodingAgentEventKind::Coverage
            && event
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("configured_unverified"))
    }));
    drop(events);

    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    drop(session);
    assert!(
        !directory.exists(),
        "session-owned hook data is removed on drop"
    );
}

#[test]
fn shell_command_quotes_the_run_directory_and_bounds_untrusted_input() {
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let unusual_root = root.path().join("space ' ; $(touch SHOULD_NOT_EXIST)");
    std::fs::create_dir(&unusual_root).unwrap();
    let mut session = HookSession::new_in(cwd.path(), &unusual_root).unwrap();

    invoke(
        &session,
        cwd.path(),
        br#"{"hook_event_name":"SubagentStart","session_id":"s","agent_id":"a","agent_type":"Explore"}"#,
    );
    invoke(&session, cwd.path(), b"not json");
    invoke(
        &session,
        cwd.path(),
        &vec![b'x'; super::MAX_HOOK_PAYLOAD_BYTES + 1],
    );

    let sink = Events::default();
    session.drain(&sink);
    let events = sink.0.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| {
                event.kind == CodingAgentEventKind::WorkItem
                    && event
                        .detail
                        .as_deref()
                        .is_some_and(|detail| detail.contains("SubagentStart"))
            })
            .count(),
        1,
        "malformed and oversized payloads must not create semantic events"
    );
    let coverage = events
        .iter()
        .filter_map(|event| event.detail.as_deref())
        .collect::<Vec<_>>();
    assert!(coverage
        .iter()
        .any(|detail| detail.contains("malformed_event")));
    assert!(coverage
        .iter()
        .any(|detail| detail.contains("oversized_event")));
    assert!(!cwd.path().join("SHOULD_NOT_EXIST").exists());
}

#[test]
fn task_lifecycle_ids_are_reported_as_work_items() {
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut session = HookSession::new_in(cwd.path(), root.path()).unwrap();
    for event_name in ["TaskCreated", "TaskCompleted"] {
        invoke_named(
            &session,
            cwd.path(),
            event_name,
            &json!({
                "hook_event_name": event_name,
                "session_id": "sess-3",
                "task_id": "task-4",
                "task_subject": "sensitive issue summary"
            })
            .to_string()
            .into_bytes(),
        );
    }

    let sink = Events::default();
    session.drain(&sink);
    let events = sink.0.lock().unwrap();
    let created = events
        .iter()
        .find(|event| {
            event.kind == CodingAgentEventKind::WorkItem
                && event
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("\"event\":\"TaskCreated\""))
        })
        .expect("task creation is captured");
    let completed = events
        .iter()
        .find(|event| {
            event.kind == CodingAgentEventKind::WorkItem
                && event
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("\"event\":\"TaskCompleted\""))
        })
        .expect("task completion is captured independently");
    assert_eq!(created.session_id.as_deref(), Some("sess-3"));
    assert_eq!(created.tool_call_id, None);
    assert_eq!(completed.tool_call_id, None);
    assert_eq!(created.source_id, None);
    assert_eq!(completed.source_id, None);
    assert!(created.detail.as_deref().unwrap().contains("task-4"));
    assert!(completed.detail.as_deref().unwrap().contains("task-4"));
    assert!(!created
        .detail
        .as_deref()
        .unwrap()
        .contains("sensitive issue summary"));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == CodingAgentEventKind::WorkItem)
            .count(),
        2,
        "source labels must not deduplicate distinct lifecycle records"
    );
}

#[test]
fn successful_task_updates_emit_only_explicit_reported_dependency_metadata() {
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut session = HookSession::new_in(cwd.path(), root.path()).unwrap();
    let settings = session.settings_json();
    assert_eq!(
        settings
            .pointer("/hooks/PostToolUse/0/matcher")
            .and_then(Value::as_str),
        Some("TaskUpdate")
    );

    invoke_named(
        &session,
        cwd.path(),
        "PostToolUse",
        &json!({
            "hook_event_name": "PostToolUse",
            "session_id": "sess-5",
            "tool_use_id": "call-6",
            "tool_name": "TaskUpdate",
            "tool_input": {
                "taskId": "task-1",
                "status": "in_progress",
                "addBlockedBy": ["task-2"],
                "addBlocks": ["task-3"],
                "taskSubject": "private summary"
            },
            "tool_response": "private result"
        })
        .to_string()
        .as_bytes(),
    );

    let sink = Events::default();
    session.drain(&sink);
    let events = sink.0.lock().unwrap();
    let work_items = events
        .iter()
        .filter(|event| event.kind == CodingAgentEventKind::WorkItem)
        .collect::<Vec<_>>();
    assert_eq!(work_items.len(), 3, "one update and two reported relations");
    let details = work_items
        .iter()
        .map(|event| serde_json::from_str::<Value>(event.detail.as_deref().unwrap()).unwrap())
        .collect::<Vec<_>>();
    let relation = |from: &str, to: &str| {
        details.iter().any(|detail| {
            detail["relation"] == "reported_depends_on"
                && detail["fromTaskId"] == from
                && detail["toTaskId"] == to
                && detail["toolUseId"] == "call-6"
        })
    };
    assert!(relation("task-1", "task-2"));
    assert!(relation("task-3", "task-1"));
    assert!(details.iter().any(|detail| {
        detail["event"] == "TaskUpdate"
            && detail["taskId"] == "task-1"
            && detail["status"] == "in_progress"
            && detail["toolUseId"] == "call-6"
    }));
    let encoded = serde_json::to_string(&work_items).unwrap();
    assert!(!encoded.contains("private summary"));
    assert!(!encoded.contains("private result"));
}

#[test]
fn incompatible_task_update_schema_reports_coverage_without_relations() {
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut session = HookSession::new_in(cwd.path(), root.path()).unwrap();
    for tool_input in [
        json!({"taskId": "task-1", "addBlockedBy": "task-2"}),
        json!({
            "taskId": "task-1",
            "addBlockedBy": (0..65).map(|id| format!("task-{id}")).collect::<Vec<_>>()
        }),
    ] {
        invoke_named(
            &session,
            cwd.path(),
            "PostToolUse",
            &json!({
                "hook_event_name": "PostToolUse",
                "session_id": "sess-5",
                "tool_use_id": "call-6",
                "tool_name": "TaskUpdate",
                "tool_input": tool_input
            })
            .to_string()
            .into_bytes(),
        );
    }

    let sink = Events::default();
    session.drain(&sink);
    let events = sink.0.lock().unwrap();
    assert!(!events
        .iter()
        .any(|event| event.kind == CodingAgentEventKind::WorkItem));
    assert!(events.iter().any(|event| {
        event.kind == CodingAgentEventKind::Coverage
            && event
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("unsupported_or_incomplete_event"))
    }));
    let encoded = serde_json::to_string(&*events).unwrap();
    assert!(!encoded.contains("task-2"));
}

#[test]
fn drain_leaves_an_in_flight_hook_record_for_the_next_poll() {
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut session = HookSession::new_in(cwd.path(), root.path()).unwrap();
    let command_line = hook_command(&session, "SubagentStart");
    let mut child = Command::new("sh")
        .args(["-c", command_line.as_str()])
        .current_dir(cwd.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(
            br#"{"hook_event_name":"SubagentStart","session_id":"s","agent_id":"a","agent_type":"Explore"}"#,
        )
        .unwrap();
    for _ in 0..1_000 {
        if std::fs::read_dir(session.tempdir.path()).unwrap().count() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let sink = Events::default();
    session.drain(&sink);
    assert!(std::fs::read_dir(session.tempdir.path()).unwrap().count() > 0);
    assert!(!sink
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|event| event.kind == CodingAgentEventKind::WorkItem));

    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "observer hook exits successfully; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    session.drain(&sink);
    assert!(sink
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|event| event.kind == CodingAgentEventKind::WorkItem));
}
