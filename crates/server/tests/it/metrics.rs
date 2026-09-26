//! Two desktop turns over the WebSocket show up in `/api/metrics`: totals,
//! a zero-filled timeline per range, and the per-model breakdown. Writes the
//! 24h response to `$CARGO_TARGET_TMPDIR/metrics.json`.
use crate::support;

use std::{path::Path, time::Duration};

use axum::{routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message};

async fn mock_completions(Json(_body): Json<Value>) -> String {
    let text = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "metrics reply"}, "finish_reason": "stop"}],
    });
    let usage = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {
            "prompt_tokens": 500,
            "completion_tokens": 40,
            "total_tokens": 540,
            "prompt_tokens_details": {"cached_tokens": 256},
        },
    });
    format!("data: {text}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

async fn chat_over_socket(base: &str, conversation_id: &str) {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(&ws_url).await.expect("connect websocket");
    socket
        .send(Message::Text(
            json!({"conversation_id": conversation_id, "message": "hello"}).to_string(),
        ))
        .await
        .expect("send chat");
    let finished = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") => return,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await;
    finished.expect("reply within timeout");
    let _ = socket.close(None).await;
}

async fn metrics(base: &str, query: &str) -> reqwest::Response {
    reqwest::get(format!("{base}/api/metrics?{query}"))
        .await
        .expect("get metrics")
}

async fn run(home: &Path) -> Value {
    let mock = serve(Router::new().route("/v1/chat/completions", post(mock_completions))).await;
    let app = support::create_test_app(
        home,
        vec![ProviderProfile {
            id: "metrics-mock".to_owned(),
            name: "metrics-mock".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            default_model: "gpt-5.4".to_owned(),
            base_url: Some(mock),
        }],
    )
    .await;
    let base = serve(app).await;

    chat_over_socket(&base, "desktop").await;
    chat_over_socket(&base, "desktop").await;

    let day: Value = metrics(&base, "range=24h&tzOffsetMinutes=420")
        .await
        .json()
        .await
        .expect("metrics json");
    let totals = &day["totals"];
    assert_eq!(day["bucketUnit"], "hour", "{day}");
    assert_eq!(day["timeline"].as_array().map(Vec::len), Some(24), "{day}");
    assert_eq!(totals["llmCalls"], 2, "{totals}");
    assert_eq!(totals["promptTokens"], 1000, "{totals}");
    assert_eq!(totals["completionTokens"], 80, "{totals}");
    assert_eq!(totals["cacheReadTokens"], 512, "{totals}");
    assert!(totals["runs"].as_i64().unwrap_or(0) >= 2, "{totals}");
    assert!(totals["messages"].as_i64().unwrap_or(0) >= 4, "{totals}");

    let last = day["timeline"].as_array().and_then(|b| b.last()).cloned();
    let last = last.expect("current bucket");
    assert_eq!(
        last["llmCalls"], 2,
        "latest bucket holds today's turns: {last}"
    );
    assert_eq!(last["promptTokens"], 1000, "{last}");

    let model = &day["models"][0];
    assert_eq!(model["model"], "gpt-5.4", "{day}");
    assert_eq!(model["totalTokens"], 1080, "{model}");

    for (range, buckets) in [("7d", 7), ("30d", 30)] {
        let body: Value = metrics(&base, &format!("range={range}&tzOffsetMinutes=-300"))
            .await
            .json()
            .await
            .expect("metrics json");
        assert_eq!(body["bucketUnit"], "day", "{body}");
        assert_eq!(
            body["timeline"].as_array().map(Vec::len),
            Some(buckets),
            "{body}"
        );
        assert_eq!(body["totals"]["llmCalls"], 2, "{body}");
    }

    let invalid = metrics(&base, "range=1y").await;
    assert!(invalid.status().is_client_error(), "{}", invalid.status());

    day
}

#[tokio::test]
async fn metrics_aggregate_desktop_turns_by_range() {
    let home = tempfile::tempdir().expect("temp home");
    let body = run(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("metrics.json");
    std::fs::write(&path, serde_json::to_string_pretty(&body).unwrap()).expect("write artifact");
}
