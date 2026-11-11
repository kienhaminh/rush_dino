//! Failure cases: streaming calls evade metrics, legacy rows double count,
//! invalid input is reported as a success, or the HTTP route omits quality.
//! Writes the observed `/api/metrics` response to `$CARGO_TARGET_TMPDIR`.

use crate::support;
use crate::support::signed::serve;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Json, Router, extract::State, http::header, response::IntoResponse, routing::post};
use futures::{SinkExt, StreamExt};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use serde_json::{Value, json};
use tokio_tungstenite::{connect_async, tungstenite::Message};

type Captured = Arc<Mutex<Vec<Value>>>;

async fn mock_completions(
    State(captured): State<Captured>,
    Json(request): Json<Value>,
) -> impl IntoResponse {
    let index = {
        let mut requests = captured.lock().unwrap();
        requests.push(request);
        requests.len() - 1
    };
    let delta = if index % 2 == 0 {
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{
            "index":0,"id":format!("quality-{index}"),"type":"function",
            "function":{"name":"read","arguments":"{}"}
        }]},"finish_reason":"tool_calls"}]})
    } else {
        json!({"choices":[{"index":0,"delta":{"content":"Finished."},"finish_reason":"stop"}]})
    };
    let finish = json!({"choices":[{"index":0,"delta":{},"finish_reason":if index % 2 == 0 {"tool_calls"} else {"stop"}}]});
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {delta}\n\ndata: {finish}\n\ndata: [DONE]\n\n"),
    )
}

fn profile(base_url: &str) -> ProviderProfile {
    ProviderProfile {
        id: "tool-quality-mock".to_owned(),
        name: "tool-quality-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{base_url}/v1")),
    }
}

async fn websocket_turn(base: &str, prompt: &str) -> Value {
    let url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(&url).await.expect("connect WebSocket");
    socket
        .send(Message::Text(
            json!({"conversation_id":"desktop", "message":prompt}).to_string(),
        ))
        .await
        .expect("send WebSocket turn");
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let event: Value = serde_json::from_str(&text).unwrap_or_default();
            match event["type"].as_str() {
                Some("assistant_message") => return event,
                Some("error") => panic!("WebSocket chat failed: {event}"),
                _ => {}
            }
        }
        panic!("WebSocket closed before assistant response");
    })
    .await
    .expect("WebSocket response within timeout");
    let _ = socket.close(None).await;
    result
}

async fn wait_for_quality(base: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response = reqwest::get(format!("{base}/api/metrics?range=24h"))
                .await
                .expect("get metrics");
            let body: Value = response.json().await.expect("metrics JSON");
            if body["toolQuality"]["recentCalls"]
                .as_array()
                .is_some_and(|calls| calls.len() >= 2)
            {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("both tool calls appear in metrics")
}

#[tokio::test]
async fn tool_quality_metrics_cover_nonstream_and_websocket_calls_once() {
    let captured: Captured = Arc::default();
    let provider = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(
                mock_completions,
            )))
            .with_state(captured.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config = rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml"))
        .expect("config");
    config.profiles = vec![profile(&provider)];
    config.chat_model_choice = Some(support::chat_on("tool-quality-mock", "tool-quality-model"));
    let mut credentials = rushdino_common::CredentialsConfig::default();
    credentials.profiles.insert(
        "tool-quality-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let base = serve(app).await;

    let http = reqwest::Client::new()
        .post(format!("{base}/api/chat"))
        .json(&json!({"message":"Exercise invalid tool arguments through HTTP."}))
        .send()
        .await
        .expect("HTTP chat request");
    let status = http.status();
    let body: Value = http.json().await.expect("HTTP chat JSON");
    assert!(status.is_success(), "HTTP chat failed: {status} {body}");
    assert_eq!(body["status"], "completed", "{body}");

    let ws = websocket_turn(
        &base,
        "Exercise the same invalid tool arguments over WebSocket.",
    )
    .await;
    assert_eq!(ws["type"], "assistant_message", "{ws}");

    let metrics = wait_for_quality(&base).await;
    let quality = &metrics["toolQuality"];
    let calls = quality["recentCalls"]
        .as_array()
        .expect("toolQuality.recentCalls");
    assert_eq!(
        calls.len(),
        2,
        "one row per tool call, not duplicated with legacy logs: {quality}"
    );
    assert!(calls.iter().all(|call| call["toolName"] == "read"));
    assert!(calls.iter().all(|call| call["status"] == "failed"));
    assert!(
        calls
            .iter()
            .all(|call| call["failureKind"] == "invalid_arguments")
    );
    assert!(
        calls
            .iter()
            .all(|call| call["judgeStatus"] == "unavailable")
    );
    assert!(
        calls
            .iter()
            .all(|call| call["relevance"].is_null() && call["usefulness"].is_null())
    );
    assert_eq!(
        quality["recordedCalls"], 2,
        "quality total must deduplicate calls"
    );
    let failures = quality["technicalFailures"]
        .as_array()
        .expect("technical failure categories");
    assert_eq!(
        failures
            .iter()
            .find(|category| category["label"] == "invalid_arguments")
            .expect("invalid argument category")["count"],
        2
    );
    let by_tool = quality["byTool"].as_array().expect("per-tool quality");
    let quality_tool = by_tool
        .iter()
        .find(|group| group["label"] == "read")
        .expect("read quality group");
    assert_eq!(quality_tool["calls"], 2);
    assert_eq!(quality_tool["errors"], 2);
    let judge_statuses = quality["judgeStatuses"]
        .as_array()
        .expect("judge status counts");
    assert_eq!(
        judge_statuses
            .iter()
            .find(|status| status["label"] == "unavailable")
            .expect("missing-key status")["count"],
        2
    );

    let tools = metrics["tools"].as_array().expect("legacy tools aggregate");
    let search = tools
        .iter()
        .find(|tool| tool["name"] == "read")
        .expect("read aggregate");
    assert_eq!(
        search["calls"], 2,
        "effective legacy aggregate must deduplicate new rows"
    );
    assert_eq!(
        search["errors"], 2,
        "both technical input failures remain errors"
    );

    let provider_requests = captured.lock().unwrap();
    assert_eq!(provider_requests.len(), 4, "two provider requests per turn");
    drop(provider_requests);
    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tool_quality_metrics.json");
    std::fs::write(
        artifact,
        serde_json::to_vec_pretty(&json!({
            "httpTurn": body["status"],
            "websocketTurn": ws["type"],
            "toolQuality": quality,
            "legacyToolAggregate": search,
        }))
        .unwrap(),
    )
    .expect("write metrics artifact");
}
