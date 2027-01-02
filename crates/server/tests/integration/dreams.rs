use crate::common::{MockModel, send_json, signed_request, test_app, text_chunk, tool_chunk};
use axum::http::{Method, StatusCode};
use chrono::TimeZone;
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

#[tokio::test]
async fn dream_model_choice_patches_via_config_runs_dream_and_clears_on_profile_delete() {
    let model = MockModel::new(vec![text_chunk("Consolidated cleanly.")]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    // Create a profile so PATCH /api/config accepts it for dream_model_choice.
    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/profiles",
            Some(json!({
                "id": "fast-dream",
                "name": "Fast Dream",
                "provider_kind": "openrouter",
                "api_key": "sk-or-test-key"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["id"], "fast-dream");

    let (status, cfg) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/config",
            Some(json!({
                "dream_model_choice": {
                    "profile_id": "fast-dream",
                    "model": "anthropic/claude-haiku-4.5"
                }
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cfg["dream_model_choice"]["profile_id"], "fast-dream");
    assert_eq!(
        cfg["dream_model_choice"]["model"],
        "anthropic/claude-haiku-4.5"
    );

    // Seed an episode so dream actually invokes the model with the overridden model name.
    state
        .memory
        .save(NewMemory::episode(
            MemoryKind::Fact,
            "Build note",
            "Always run fmt",
        ))
        .await
        .unwrap();
    let (status, run) = send_json(&app, signed_request(Method::POST, "/api/dreams", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run["status"], "completed");
    let reqs = model.recorded_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].model.as_deref(), Some("anthropic/claude-haiku-4.5"));

    // Deleting the profile clears dream_model_choice cleanly.
    let (status, _) = send_json(
        &app,
        signed_request(Method::DELETE, "/api/profiles/fast-dream", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(state.providers.config().dream_model_choice.is_none());
}
