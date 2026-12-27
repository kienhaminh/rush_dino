use serde_json::json;

use super::*;

fn fenced(mission: Option<&str>, actor: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.to_owned(),
        mission_id: mission.map(str::to_owned),
        space_binding: crate::space_binding::SpaceBinding::legacy_pinned(
            mission.unwrap_or_default(),
            "/tmp/space",
        ),
        ..ToolExecutionContext::default()
    }
}

#[test]
fn records_a_fenced_call_with_its_short_arguments_only() {
    let log = ToolActivityLog::new();
    let args = json!({
        "path": "App.canvas/Home.svg",
        "content": "<svg>…</svg>",
        "action": "write_file",
        "space_id": "space-1",
        "expected_modified_at": "2026-12-07T00:00:00Z",
    });
    let ticket = log
        .started(&fenced(Some("m1"), "pixel"), "call-1", "space", &args)
        .expect("recorded");
    let calls = log.for_mission("m1");
    let call = &calls["pixel"][0];
    assert_eq!(call.tool, "space");
    assert_eq!(call.arg("path"), Some("App.canvas/Home.svg"));
    assert_eq!(call.arg("action"), Some("write_file"));
    assert_eq!(call.arg("content"), None, "contents are never kept");
    assert_eq!(call.arg("expected_modified_at"), None);
    assert!(call.running());

    log.finished(&ticket, false);
    let call = &log.for_mission("m1")["pixel"][0];
    assert!(!call.running());
    assert!(!call.failed);
}

#[test]
fn an_unfenced_turn_or_one_without_a_mission_is_tracked_globally_but_not_per_mission() {
    let log = ToolActivityLog::new();
    let args = json!({ "path": "a.md" });
    let mut open = fenced(Some("m1"), "main");
    open.space_binding = crate::space_binding::SpaceBinding::None;
    assert!(log.started(&open, "c", "read", &args).is_some());
    assert!(log
        .started(&fenced(None, "peer-a"), "c2", "edit", &args)
        .is_some());
    assert!(log.for_mission("m1").is_empty());
    let peers = log.active_peers("main");
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].bot_id, "peer-a");
    assert_eq!(peers[0].running_tool.as_deref(), Some("edit"));
    assert_eq!(peers[0].recent_paths, vec!["a.md".to_owned()]);
}

#[test]
fn an_empty_actor_is_main_and_failures_are_kept() {
    let log = ToolActivityLog::new();
    let ticket = log
        .started(
            &fenced(Some("m2"), " "),
            "c",
            "edit",
            &json!({ "path": "x.svg" }),
        )
        .unwrap();
    log.finished(&ticket, true);
    let call = &log.for_mission("m2")["main"][0];
    assert!(call.failed);
}

#[test]
fn keeps_the_latest_calls_per_bot_with_growing_sequence_numbers() {
    let log = ToolActivityLog::new();
    let context = fenced(Some("m3"), "pixel");
    for i in 0..(KEPT_CALLS + 3) {
        log.started(
            &context,
            &format!("c{i}"),
            "read",
            &json!({ "path": format!("f{i}.svg") }),
        );
    }
    let calls = &log.for_mission("m3")["pixel"];
    assert_eq!(calls.len(), KEPT_CALLS);
    assert_eq!(
        calls.last().unwrap().arg("path"),
        Some(format!("f{}.svg", KEPT_CALLS + 2).as_str())
    );
    assert!(calls.windows(2).all(|w| w[0].seq < w[1].seq));
}

#[test]
fn long_arguments_are_cut_and_a_quiet_mission_is_forgotten() {
    let log = ToolActivityLog::new();
    let long = "a".repeat(MAX_ARG_CHARS + 50);
    let then = Utc::now() - chrono_span(FORGET_AFTER) - chrono::Duration::seconds(1);
    log.record_start(
        Some("old"),
        "main",
        "c",
        "read",
        &json!({ "path": long }),
        then,
    );
    assert_eq!(
        log.for_mission("old")["main"][0]
            .arg("path")
            .unwrap()
            .chars()
            .count(),
        MAX_ARG_CHARS
    );
    log.record_start(Some("new"), "main", "c", "read", &json!({}), Utc::now());
    assert!(log.for_mission("old").is_empty());
    assert_eq!(log.for_mission("new").len(), 1);
}

#[test]
fn pre_write_conflict_warns_once_per_run_on_same_file_or_subdir_and_ignores_self() {
    let log = ToolActivityLog::new();
    let root = Path::new("/repo");
    let now = Utc::now();
    log.record_start(
        None,
        "peer-a",
        "c1",
        "edit",
        &json!({ "path": "src/auth/login.rs" }),
        now,
    );

    // Self-edit never conflicts.
    assert!(log
        .check_pre_write_conflict_at(
            "run-1",
            "peer-a",
            Path::new("/repo/src/auth/login.rs"),
            root,
            now
        )
        .is_none());

    // Exact same file conflicts once per run, then allows retry.
    let c1 = log
        .check_pre_write_conflict_at(
            "run-2",
            "peer-b",
            Path::new("/repo/src/auth/login.rs"),
            root,
            now,
        )
        .expect("should warn once on same file");
    assert_eq!(c1.bot_id, "peer-a");
    assert!(c1.same_file);
    assert!(log
        .check_pre_write_conflict_at(
            "run-2",
            "peer-b",
            Path::new("/repo/src/auth/login.rs"),
            root,
            now
        )
        .is_none());

    // Sibling file in the same non-root subdir conflicts on a fresh run.
    let c2 = log
        .check_pre_write_conflict_at(
            "run-3",
            "peer-b",
            Path::new("/repo/src/auth/token.rs"),
            root,
            now,
        )
        .expect("should warn on sibling file in same subdir");
    assert_eq!(c2.bot_id, "peer-a");
    assert!(!c2.same_file);

    // Sibling file at workspace root does not trigger broad conflict.
    log.record_start(
        None,
        "peer-a",
        "c2",
        "write",
        &json!({ "path": "README.md" }),
        now,
    );
    assert!(log
        .check_pre_write_conflict_at("run-4", "peer-b", Path::new("/repo/Cargo.toml"), root, now)
        .is_none());
}
