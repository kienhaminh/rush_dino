//! A reply fetched through conversation deltas names the message it saved, and users never rate
//! replies (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - the delta omits the saved reply's id, so the desktop app keeps a
//!   local id for a live reply and cannot address it (its panel state);
//! - the id names the turn's tool-call message instead of its final reply;
//! - the removed feedback or seen endpoint still accepts a report for that reply.
//!
//! Writes `$CARGO_TARGET_TMPDIR/streamed_reply.json`.

use crate::support::{mock_provider::setup, mock_provider::Mock, server::write_artifact};
use reqwest::{Method, StatusCode};
use serde_json::json;

async fn assistant_messages(pool: &sqlx::SqlitePool, conversation: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id=? AND role='assistant' ORDER BY created_at",
    )
    .bind(conversation)
    .fetch_all(pool)
    .await
    .expect("assistant messages")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_delta_reply_names_its_saved_message() {
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), Mock::new("Use tabs.".to_owned())).await;
    // A tool call first, so the turn saves an assistant message before the reply.
    let reply = api
        .turn("desktop", r#"call tool_search {"query":"indent"}"#)
        .await;

    let saved = assistant_messages(&pool, "desktop").await;
    assert!(
        saved.len() >= 2,
        "the tool call and the reply are saved: {saved:?}"
    );
    let saved = saved.last().expect("saved reply").clone();
    assert_eq!(reply["id"], json!(saved), "{reply}");
    let mut removed = Vec::new();
    for route in ["feedback", "seen"] {
        let (status, _) = api
            .call(
                Method::POST,
                &format!("/api/conversations/desktop/messages/{saved}/{route}"),
                Some(json!({"rating": "down"})),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{route} is still routed");
        removed.push(json!({"route": route, "status": status.as_u16()}));
    }
    write_artifact(
        "streamed_reply.json",
        &json!({"delivered": reply, "savedMessageId": saved, "removedRoutes": removed}),
    );
}
