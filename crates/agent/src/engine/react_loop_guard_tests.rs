use rushdino_common::models::ToolCall;
use serde_json::json;

use super::TurnGuard;

fn call(name: &str, args: serde_json::Value) -> ToolCall {
    ToolCall {
        id: format!("id-{name}"),
        name: name.to_owned(),
        arguments: args,
    }
}

#[test]
fn consecutive_identical_tool_calls_soft_refuse_at_limit_and_hard_stall_if_repeated_again() {
    let mut guard = TurnGuard::new(3);
    let read_call = call("read", json!({"path": "a.rs"}));

    assert!(guard.refusal(&read_call, None, false).is_none());
    assert!(guard.refusal(&read_call, None, false).is_none());
    let refusal = guard
        .refusal(&read_call, None, false)
        .expect("third identical consecutive call should be refused");
    assert_eq!(refusal.kind, "loop_stall");
    assert!(refusal.message.contains("called 3 times in a row"));
    // Soft refusal at `limit`: lets the agent pivot or call `send_user`.
    assert!(!guard.stalled());

    // Repeating again after the refusal triggers the hard safety ceiling.
    let second_refusal = guard
        .refusal(&read_call, None, false)
        .expect("fourth identical consecutive call should hard-stall");
    assert_eq!(second_refusal.kind, "loop_stall");
    assert!(guard.stalled());
}

#[test]
fn pivoting_after_soft_refusal_resets_repeat_guard_without_stalling() {
    let mut guard = TurnGuard::new(3);
    let read_a = call("read", json!({"path": "a.rs"}));
    let read_b = call("read", json!({"path": "b.rs"}));

    assert!(guard.refusal(&read_a, None, false).is_none());
    assert!(guard.refusal(&read_a, None, false).is_none());
    assert!(guard.refusal(&read_a, None, false).is_some());
    assert!(!guard.stalled());

    // Pivoting to a different file or tool succeeds and does not stall.
    assert!(guard.refusal(&read_b, None, false).is_none());
    assert!(!guard.stalled());
}

#[test]
fn alternating_two_tool_cycle_soft_refuses_at_limit_and_hard_stalls_if_continued() {
    let mut guard = TurnGuard::new(3);
    let edit_call = call(
        "edit",
        json!({"path": "a.rs", "oldText": "x", "newText": "y"}),
    );
    let read_call = call("read", json!({"path": "a.rs"}));

    // Cycle 1: edit -> read
    assert!(guard.refusal(&edit_call, None, false).is_none());
    assert!(guard.refusal(&read_call, None, false).is_none());
    // Cycle 2: edit -> read
    assert!(guard.refusal(&edit_call, None, false).is_none());
    assert!(guard.refusal(&read_call, None, false).is_none());
    // Cycle 3: edit -> read (completes 3 alternating pairs -> soft refusal)
    assert!(guard.refusal(&edit_call, None, false).is_none());
    let refusal = guard
        .refusal(&read_call, None, false)
        .expect("third identical alternating pair should be refused");
    assert_eq!(refusal.kind, "loop_stall");
    assert!(
        refusal.message.contains("alternated 3 times in a row"),
        "{}",
        refusal.message
    );
    assert!(!guard.stalled());

    // Continuing the same alternating cycle past the refusal triggers hard stall.
    let second_refusal = guard
        .refusal(&edit_call, None, false)
        .expect("continuing the alternating cycle after refusal should hard-stall");
    assert_eq!(second_refusal.kind, "loop_stall");
    assert!(guard.stalled());
}

#[test]
fn distinct_arguments_do_not_trip_alternating_cycle_guard() {
    let mut guard = TurnGuard::new(3);
    for i in 0..4 {
        let edit_call = call("edit", json!({"path": format!("file_{i}.rs")}));
        let read_call = call("read", json!({"path": format!("file_{i}.rs")}));
        assert!(guard.refusal(&edit_call, None, false).is_none());
        assert!(guard.refusal(&read_call, None, false).is_none());
    }
    assert!(!guard.stalled());
}
