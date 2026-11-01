//! A blocking `/api/chat` turn and a streamed `/api/ws/chat` turn against the same
//! Anthropic fixture persist the same model reasoning on every assistant message.
//! Writes `$CARGO_TARGET_TMPDIR/reasoning_persistence.json`.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::support::{self, signed::serve};

const PLAN_THOUGHT: &str = "The user wants a card; present it first.";
const PROMPT: &str = "show me a card";
const WRAP_THOUGHT: &str = "The card is shown; close briefly.";

type Captured = Arc<Mutex<Vec<Value>>>;

fn is_main_turn(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "message"))
}

fn after_tool_result(body: &Value) -> bool {
    body["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| !message.to_string().contains(PROMPT))
}

fn sse(events: &[Value]) -> Response {
    let body: String = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    ([("content-type", "text/event-stream")], body).into_response()
}

async fn anthropic(State(captured): State<Captured>, Json(body): Json<Value>) -> Response {
    let call_id = {
        let mut captured = captured.lock().unwrap();
        captured.push(body.clone());
        format!("call_card_{}", captured.len())
    };
    let streaming = body["stream"] == true;
    let usage = json!({"input_tokens": 10, "output_tokens": 2});
    if !is_main_turn(&body) {
        let text = "aux reply";
        if streaming {
            return sse(&[
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
                json!({"type": "message_delta", "usage": {"output_tokens": 2}}),
                json!({"type": "message_stop"}),
            ]);
        }
        return Json(json!({"content": [{"type": "text", "text": text}], "stop_reason": "end_turn", "usage": usage})).into_response();
    }
    if !after_tool_result(&body) {
        let card = json!({"fallbackText": "Card", "blocks": [{"type": "formatted_text", "text": "Card", "format": "plain_text"}]});
        if streaming {
            return sse(&[
                json!({"type": "message_start", "message": {"usage": {"input_tokens": 10}}}),
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": PLAN_THOUGHT}}),
                json!({"type": "content_block_stop", "index": 0}),
                json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": call_id, "name": "message", "input": {}}}),
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": card.to_string()}}),
                json!({"type": "content_block_stop", "index": 1}),
                json!({"type": "message_delta", "usage": {"output_tokens": 2}}),
                json!({"type": "message_stop"}),
            ]);
        }
        return Json(json!({
            "content": [
                {"type": "thinking", "thinking": PLAN_THOUGHT, "signature": "sig"},
                {"type": "tool_use", "id": call_id, "name": "message", "input": card}
            ],
            "stop_reason": "tool_use",
            "usage": usage
        }))
        .into_response();
    }
    if streaming {
        return sse(&[
            json!({"type": "message_start", "message": {"usage": {"input_tokens": 10}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": WRAP_THOUGHT}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Done."}}),
            json!({"type": "message_delta", "usage": {"output_tokens": 2}}),
            json!({"type": "message_stop"}),
        ]);
    }
    Json(json!({
        "content": [
            {"type": "thinking", "thinking": WRAP_THOUGHT, "signature": "sig"},
            {"type": "text", "text": "Done."}
        ],
        "stop_reason": "end_turn",
        "usage": usage
    }))
    .into_response()
}

async fn assistant_thinking(pool: &sqlx::SqlitePool, conversation_id: &str) -> Vec<Value> {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT content, tool_calls, thinking FROM messages WHERE conversation_id = ? AND role = 'assistant' ORDER BY created_at ASC",
    )
    .bind(conversation_id)
    .fetch_all(pool)
    .await
    .expect("assistant messages");
    rows.into_iter()
        .map(|(content, tool_calls, thinking)| {
            json!({"content": content, "toolCall": tool_calls.is_some(), "thinking": thinking})
        })
        .collect()
}

async fn create_conversation(client: &reqwest::Client, base: &str) -> String {
    let created: Value = client
        .post(format!("{base}/api/conversations"))
        .json(&json!({"title": "reasoning", "source": "mobile"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    created["id"].as_str().expect("conversation id").to_owned()
}

// Failure modes: the blocking turn drops reasoning the provider returned; one path
// keeps reasoning only on the final reply and loses it on the tool-call message;
// the streamed turn persists reasoning the blocking turn does not, so the same
// conversation reads differently depending on the transport that ran it; the streamed
// tool call loses its arguments when a thinking block comes before it.
#[tokio::test]
async fn blocking_and_streamed_turns_persist_the_same_reasoning() {
    let home = tempfile::tempdir().unwrap();
    let captured: Captured = Arc::default();
    let anthropic_base = serve(
        Router::new()
            .route("/v1/messages", post(anthropic))
            .with_state(captured.clone()),
    )
    .await;
    let config = AppConfig {
        profiles: vec![ProviderProfile {
            id: "anthropic-chat".into(),
            name: "anthropic-chat".into(),
            provider_kind: Provider::Anthropic,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(anthropic_base),
        }],
        chat_model_choice: Some(crate::support::chat_on("anthropic-chat", "claude-sonnet-5")),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "anthropic-chat".into(),
        ProfileSecrets {
            api_key: Some("fixture-only-key".into()),
            ..Default::default()
        },
    );
    let base = serve(support::build_test_app(home.path(), config, credentials).await).await;

    let client = reqwest::Client::new();
    let blocking_id = create_conversation(&client, &base).await;
    let blocking: Value = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": PROMPT, "profile_id": "anthropic-chat", "conversation_id": blocking_id}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(blocking["content"], "Card", "{blocking}");

    let streamed_id = create_conversation(&client, &base).await;
    assert_ne!(blocking_id, streamed_id);
    let (mut socket, _) = connect_async(base.replacen("http://", "ws://", 1) + "/api/ws/chat")
        .await
        .unwrap();
    socket
        .send(Message::Text(
            json!({"message": PROMPT, "profile_id": "anthropic-chat", "conversation_id": streamed_id})
                .to_string(),
        ))
        .await
        .unwrap();
    let mut streamed_thinking = String::new();
    tokio::time::timeout(Duration::from_secs(25), async {
        while let Some(frame) = socket.next().await {
            let Message::Text(text) = frame.unwrap() else {
                continue;
            };
            let event: Value = serde_json::from_str(&text).unwrap();
            assert_ne!(event["type"], "error", "{event}");
            if let Some(delta) = event["thinking_delta"].as_str() {
                streamed_thinking.push_str(delta);
            }
            if event["type"] == "assistant_message" {
                return;
            }
        }
        panic!("socket closed before the reply");
    })
    .await
    .expect("streamed reply within timeout");
    let _ = socket.close(None).await;

    let pool = support::server::open_db(home.path()).await;
    let blocking_rows = assistant_thinking(&pool, &blocking_id).await;
    let streamed_rows = assistant_thinking(&pool, &streamed_id).await;
    support::server::write_artifact(
        "reasoning_persistence.json",
        &json!({
            "blocking": blocking_rows,
            "streamed": streamed_rows,
            "streamedThinkingDeltas": streamed_thinking,
            "providerCalls": *captured.lock().unwrap(),
        }),
    );

    let expected = vec![
        json!({"content": "", "toolCall": true, "thinking": PLAN_THOUGHT}),
        json!({"content": "Card", "toolCall": false, "thinking": WRAP_THOUGHT}),
    ];
    assert_eq!(blocking_rows, expected, "blocking turn");
    assert_eq!(streamed_rows, expected, "streamed turn");
    assert_eq!(streamed_thinking, format!("{PLAN_THOUGHT}{WRAP_THOUGHT}"));
}
