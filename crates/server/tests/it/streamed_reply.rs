//! A reply streamed over the chat socket names the message it saved, and users never rate
//! replies (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - the `assistant_message` frame omits the saved reply's id, so the desktop app keeps a
//!   local id for a live reply and cannot address it (its panel state);
//! - the id names the turn's tool-call message instead of its final reply;
//! - the removed feedback or seen endpoint still accepts a report for that reply.
//!
//! Writes `$CARGO_TARGET_TMPDIR/streamed_reply.json`.

use crate::support::{mock_provider::setup, mock_provider::Mock, server::write_artifact};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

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
async fn a_streamed_reply_names_its_saved_message() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{client::IntoClientRequest, Message},
    };

    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), Mock::new("Use tabs.".to_owned())).await;
    let mut request = (api.base.replacen("http://", "ws://", 1) + "/api/ws/chat")
        .into_client_request()
        .expect("websocket request");
    request.headers_mut().insert(
        "authorization",
        api.authorization("GET", "/api/ws/chat", b"")
            .parse()
            .unwrap(),
    );
    let (mut socket, _) = connect_async(request).await.expect("connect websocket");
    socket
        .send(Message::Text(
            // A tool call first, so the turn saves an assistant message before the reply.
            json!({"conversation_id": "desktop", "message": r#"call tool_search {"query":"indent"}"#})
                .to_string(),
        ))
        .await
        .expect("send chat");
    let reply = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") => return payload,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await
    .expect("reply within timeout");
    let _ = socket.close(None).await;

    let saved = assistant_messages(&pool, "desktop").await;
    assert!(
        saved.len() >= 2,
        "the tool call and the reply are saved: {saved:?}"
    );
    let saved = saved.last().expect("saved reply").clone();
    assert_eq!(reply["message_id"], json!(saved), "{reply}");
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
        &json!({"frame": reply, "savedMessageId": saved, "removedRoutes": removed}),
    );
}
