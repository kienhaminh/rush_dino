//! Real HTTP and WebSocket turns check that tool schemas are loaded on demand,
//! the selected schema reaches the next provider request, and the next turn resets.
//! Writes `$CARGO_TARGET_TMPDIR/tool_discovery.json`.

use crate::support;
use crate::support::signed::serve;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, http::header, response::IntoResponse, routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::{json, Value};
use tokio_tungstenite::{connect_async, tungstenite::Message};

type Captured = Arc<Mutex<Vec<Value>>>;

async fn mock_completions(
    State(captured): State<Captured>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let index = {
        let mut requests = captured.lock().unwrap();
        requests.push(body);
        requests.len() - 1
    };
    let chunk = if index % 2 == 0 {
        json!({
            "id": format!("discovery-{index}"),
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0,
                "id": format!("call-{index}"),
                "type": "function",
                "function": {"name": "tool_search", "arguments": "{\"query\":\"memory_search\"}"}
            }]}, "finish_reason": null}],
        })
    } else {
        json!({
            "id": format!("final-{index}"),
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "Discovery completed."}, "finish_reason": null}],
        })
    };
    let finish = json!({
        "id": format!("finish-{index}"),
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {}, "finish_reason": if index % 2 == 0 { "tool_calls" } else { "stop" }}],
    });
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: {finish}\n\ndata: [DONE]\n\n"),
    )
}

fn profile(base_url: &str) -> ProviderProfile {
    ProviderProfile {
        id: "tool-discovery-mock".to_owned(),
        name: "tool-discovery-mock".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "tool-discovery-model".to_owned(),
        base_url: Some(base_url.to_owned()),
    }
}

fn tool_names(request: &Value) -> Vec<String> {
    let mut names: Vec<_> = request["tools"]
        .as_array()
        .expect("provider tools array")
        .iter()
        .map(|tool| {
            tool["function"]["name"]
                .as_str()
                .expect("tool function name")
                .to_owned()
        })
        .collect();
    names.sort();
    names
}

fn system_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .filter(|message| message["role"] == "system" || message["role"] == "developer")
        .map(|message| message["content"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

async fn websocket_turn(base: &str, prompt: &str) -> Value {
    let url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(url).await.expect("connect websocket");
    socket
        .send(Message::Text(
            json!({"conversation_id": "desktop", "message": prompt}).to_string(),
        ))
        .await
        .expect("send websocket turn");
    let response = tokio::time::timeout(Duration::from_secs(25), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") => return payload,
                Some("error") => panic!("websocket chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("websocket closed before assistant reply");
    })
    .await
    .expect("websocket reply within timeout");
    let _ = socket.close(None).await;
    response
}

#[tokio::test]
async fn http_and_websocket_turns_load_deferred_schemas_then_reset() {
    let captured: Captured = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(captured.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("temp home");
    let app = support::create_test_app(home.path(), vec![profile(&mock)]).await;
    let base = serve(app).await;

    let http = reqwest::Client::new()
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "Use memory search to find prior decisions."}))
        .send()
        .await
        .expect("HTTP chat request");
    let status = http.status();
    let http_body: Value = http.json().await.expect("HTTP chat response JSON");
    assert!(
        status.is_success(),
        "HTTP chat failed: {status} {http_body}"
    );
    assert_eq!(http_body["status"], "completed");
    assert!(http_body["content"]
        .as_str()
        .unwrap()
        .contains("Discovery completed"));

    let config_response = reqwest::Client::new()
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"tool_selection": "agent"}}))
        .send()
        .await
        .expect("change selection mode");
    assert!(config_response.status().is_success());
    let config: Value = config_response.json().await.expect("updated config");
    assert_eq!(config["agent"]["tool_selection"], "agent");
    let invalid = reqwest::Client::new()
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"tool_selection": "unknown"}}))
        .send()
        .await
        .expect("invalid selection mode");
    assert!(!invalid.status().is_success());

    let ws_body = websocket_turn(&base, "Use memory search for the next turn.").await;
    assert_eq!(ws_body["type"], "assistant_message");

    let requests = captured.lock().unwrap().clone();
    assert_eq!(
        requests.len(),
        4,
        "each turn makes a search call and a final call"
    );
    let core_and_search = vec![
        "command".to_owned(),
        "message".to_owned(),
        "project".to_owned(),
        "request_user_input".to_owned(),
        "skill_search".to_owned(),
        "tool_search".to_owned(),
    ];
    assert_eq!(tool_names(&requests[0]), core_and_search);
    assert!(tool_names(&requests[1]).contains(&"memory_search".to_owned()));
    assert_eq!(tool_names(&requests[2]), core_and_search);
    assert!(tool_names(&requests[3]).contains(&"memory_search".to_owned()));
    for request in [&requests[0], &requests[2]] {
        assert!(request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["function"]["name"] != "memory_search"));
        let system = system_text(request);
        assert!(
            system.contains("Tool name index:"),
            "tool guidance missing: {system}"
        );
        assert!(
            system.contains("memory_search"),
            "the scoped tool name index should include the deferred tool: {system}"
        );
        assert!(
            system.contains("Main coordinates Project work directly."),
            "Main's Project dispatch guidance is missing: {system}"
        );
        assert!(
            !system.contains("Search root MEMORY.md and memory/daily/*.md files"),
            "deferred tool description leaked into the system prompt"
        );
    }
    assert!(requests[1]["tools"].as_array().unwrap().iter().any(|tool| {
        tool["function"]["description"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Search root MEMORY.md")
    }));

    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tool_discovery.json");
    std::fs::write(
        artifact,
        serde_json::to_string_pretty(&json!({
            "httpTurn": http_body["status"],
            "websocketTurn": ws_body["type"],
            "providerRequests": requests.len(),
            "firstTurnInitialTools": tool_names(&requests[0]),
            "firstTurnAfterSearchTools": tool_names(&requests[1]),
            "secondTurnInitialTools": tool_names(&requests[2]),
            "secondTurnAfterSearchTools": tool_names(&requests[3]),
            "deferredDescriptionInSystemPrompt": false
        }))
        .unwrap(),
    )
    .unwrap();
}
