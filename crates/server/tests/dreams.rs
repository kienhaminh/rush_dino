mod common;

use axum::http::{Method, StatusCode};
use chrono::TimeZone;
use common::{MockModel, send_json, signed_request, test_app, text_chunk, tool_chunk};
use rushdino_agent::memory::{MemoryKind, NewMemory};
use rushdino_server::runtime::dream::is_due;
use serde_json::json;

#[test]
fn nightly_schedule_runs_once_at_or_after_target_local_hour() {
    let before = chrono::Local
        .with_ymd_and_hms(2027, 1, 1, 2, 59, 0)
        .unwrap();
    let at_hour = chrono::Local.with_ymd_and_hms(2027, 1, 1, 3, 0, 0).unwrap();
    let later = chrono::Local
        .with_ymd_and_hms(2027, 1, 1, 4, 15, 0)
        .unwrap();

    assert!(!is_due(before, 3, false));
    assert!(is_due(at_hour, 3, false));
    assert!(is_due(later, 3, false));
    assert!(!is_due(at_hour, 3, true));
}

#[tokio::test]
async fn main_turn_links_saved_memory_to_session_and_triggers_dream_run() {
    // Turn 1: Main saves a memory via tool -> replies
    // Dream run: Dreamer inspects and summarizes
    let model = MockModel::new(vec![
        tool_chunk(
            "t1",
            "memory",
            json!({
                "action": "save",
                "tier": "episode",
                "kind": "fact",
                "title": "Server schedule",
                "content": "Dreaming runs nightly at 3 AM"
            }),
        ),
        text_chunk("Noted."),
        text_chunk("Reviewed 1 episode from desktop; kept as episode pending more evidence."),
    ]);
    let (app, state, _tmp) = test_app(Some(model)).await;

    // Chat turn triggers tool call saving an episode linked to session `desktop`
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "dream at 3am" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let active = state
        .memory
        .list_active(None, None, None, 10)
        .await
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].session_id.as_deref(), Some("desktop"));
    assert_eq!(active[0].source_seq, Some(1));

    // Trigger manual dream run via HTTP
    let (status, run) = send_json(&app, signed_request(Method::POST, "/api/dreams", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run["status"], "completed");
    assert_eq!(run["episodes_processed"], 1);

    // List dream history via HTTP
    let (status, history) = send_json(&app, signed_request(Method::GET, "/api/dreams", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["items"].as_array().unwrap().len(), 1);

    // Seed another fresh episode to ensure skipped behavior isn't confused when idle next
    let _ = state
        .memory
        .save(NewMemory::rule(MemoryKind::Profile, "Name", "Kien"))
        .await
        .unwrap();
}
