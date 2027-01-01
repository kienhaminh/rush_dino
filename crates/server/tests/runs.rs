mod common;

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk, tool_chunk};
use rushdino_agent::provider::types::{ChatChunk, ChatRequest};
use rushdino_agent::react_loop::ModelClient;
use rushdino_common::Result;
use serde_json::json;
use tokio::sync::{Notify, mpsc};

struct GatedModel {
    release: Arc<Notify>,
}

#[async_trait]
impl ModelClient for GatedModel {
    async fn stream(&self, _request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let (tx, rx) = mpsc::channel(2);
        let release = Arc::clone(&self.release);
        tokio::spawn(async move {
            release.notified().await;
            let _ = tx.send(text_chunk("Unblocked reply")).await;
        });
        Ok(rx)
    }
}

#[tokio::test]
async fn post_runs_executes_main_bot_tools_and_updates_conversation_snapshot() {
    let model = MockModel::new(vec![
        tool_chunk("c1", "update_status", json!({ "status": "Writing hello" })),
        tool_chunk(
            "c2",
            "write_file",
            json!({ "path": "hello.txt", "content": "from desktop main" }),
        ),
        text_chunk("Done writing hello.txt"),
    ]);
    let (app, _state, tmp) = test_app(Some(model)).await;

    let (status, run) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/runs",
            Some(json!({ "message": "create hello.txt", "conversationId": "desktop" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let run_id = run["id"].as_str().unwrap().to_owned();
    assert_eq!(run["state"], "running");

    let mut final_state = String::new();
    for _ in 0..40 {
        let (_, detail) = send_json(
            &app,
            signed_request(Method::GET, &format!("/api/runs/{run_id}"), None),
        )
        .await;
        final_state = detail["snapshot"]["state"].as_str().unwrap().to_owned();
        if final_state != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert_eq!(final_state, "completed");

    let disk = std::fs::read_to_string(tmp.0.join("hello.txt")).unwrap();
    assert_eq!(disk, "from desktop main");

    let (status, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updates["kind"], "snapshot");
    let messages = updates["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 6);
    assert_eq!(messages[0]["message"]["content"], "create hello.txt");
    assert_eq!(messages[5]["message"]["content"], "Done writing hello.txt");
    assert!(updates["state"]["activeRun"].is_null());
}

#[tokio::test]
async fn post_chat_returns_sync_reply_and_persists_turn() {
    let model = MockModel::new(vec![text_chunk("Short reply")]);
    let (app, _state, _tmp) = test_app(Some(model)).await;

    let (status, reply) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "ping" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["content"], "Short reply");
    assert_eq!(reply["status"], "completed");

    let (_, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    let messages = updates["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["message"]["content"], "ping");
    assert_eq!(messages[1]["message"]["content"], "Short reply");
}

#[tokio::test]
async fn post_runs_persists_user_message_before_model_finishes() {
    let release = Arc::new(Notify::new());
    let model = Arc::new(GatedModel {
        release: Arc::clone(&release),
    });
    let (app, _state, _tmp) = test_app(Some(model)).await;

    let (status, run) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/runs",
            Some(json!({ "message": "hello live status", "conversationId": "desktop" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(run["state"], "running");

    // Immediately while the model is still thinking, the user message must already be persisted
    // so Desktop clears optimistic send state and reveals the bot's live status row.
    let (status, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let messages = updates["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["message"]["role"], "user");
    assert_eq!(messages[0]["message"]["content"], "hello live status");
    assert_eq!(updates["state"]["activeRun"]["state"], "running");

    release.notify_one();
    let run_id = run["id"].as_str().unwrap();
    for _ in 0..40 {
        let (_, detail) = send_json(
            &app,
            signed_request(Method::GET, &format!("/api/runs/{run_id}"), None),
        )
        .await;
        if detail["snapshot"]["state"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    let (_, after) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    let final_msgs = after["messages"].as_array().unwrap();
    assert_eq!(final_msgs.len(), 2);
    assert_eq!(final_msgs[1]["message"]["content"], "Unblocked reply");
}
