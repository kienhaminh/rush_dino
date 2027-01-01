mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk};
use serde_json::json;

#[tokio::test]
async fn creates_custom_bot_refuses_deleting_main_and_supports_uniform_direct_chat() {
    let model = MockModel::new(vec![
        text_chunk("Hey, I'm Coder."),
        text_chunk("Hi, I am Coder."),
    ]);
    let (app, state, _tmp) = test_app(Some(model)).await;

    // Create a custom bot (triggers background LLM greeting)
    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "id": "coder",
                "name": "Coder",
                "instructions": "Focus on Rust"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["id"], "coder");
    assert_eq!(created["isMain"], false);

    // Wait briefly for the background greeting to finish before sending a direct message
    for _ in 0..40 {
        if state.bus.active_run_for("bot:coder").is_none()
            && state.store.latest_seq("bot:coder").await.unwrap().is_some()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    // Main is default and cannot be deleted
    let (status, _) = send_json(&app, signed_request(Method::DELETE, "/api/bots/main", None)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Direct message to custom bot runs through the exact same bot turn pipeline
    let (status, receipt) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/bots/coder/messages",
            Some(json!({ "message": "hello coder" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["botId"], "coder");
    assert_eq!(receipt["conversationId"], "bot:coder");

    // Wait briefly for the spawned turn to finish and persist messages tagged with bot_id = "coder"
    for _ in 0..40 {
        if state.bus.active_run_for("bot:coder").is_none() {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE session_id = 'bot:coder'")
                    .fetch_one(state.store.pool())
                    .await
                    .unwrap();
            if count >= 3 {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let bot_id: String = sqlx::query_scalar("SELECT bot_id FROM sessions WHERE id = 'bot:coder'")
        .fetch_one(state.store.pool())
        .await
        .unwrap();
    assert_eq!(bot_id, "coder");

    let msg_bots: Vec<String> =
        sqlx::query_scalar("SELECT bot_id FROM messages WHERE session_id = 'bot:coder'")
            .fetch_all(state.store.pool())
            .await
            .unwrap();
    assert_eq!(msg_bots, vec!["coder", "coder", "coder"]);

    // Custom bot CAN be deleted
    let (status, deleted) = send_json(
        &app,
        signed_request(Method::DELETE, "/api/bots/coder", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["deleted"], true);
}
