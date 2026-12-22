use serde_json::json;

use super::*;

fn fenced(mission: Option<&str>, actor: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.to_owned(),
        mission_id: mission.map(str::to_owned),
        space_binding: crate::mission_folders::SpaceBinding::legacy_pinned(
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
fn an_unfenced_turn_or_one_without_a_mission_is_not_recorded() {
    let log = ToolActivityLog::new();
    let args = json!({ "path": "a.md" });
    let mut open = fenced(Some("m1"), "main");
    open.space_binding = crate::mission_folders::SpaceBinding::None;
    assert!(log.started(&open, "c", "read", &args).is_none());
    assert!(log
        .started(&fenced(None, "main"), "c", "read", &args)
        .is_none());
    assert!(log.for_mission("m1").is_empty());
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
    log.record_start("old", "main", "c", "read", &json!({ "path": long }), then);
    assert_eq!(
        log.for_mission("old")["main"][0]
            .arg("path")
            .unwrap()
            .chars()
            .count(),
        MAX_ARG_CHARS
    );
    log.record_start("new", "main", "c", "read", &json!({}), Utc::now());
    assert!(log.for_mission("old").is_empty());
    assert_eq!(log.for_mission("new").len(), 1);
}
