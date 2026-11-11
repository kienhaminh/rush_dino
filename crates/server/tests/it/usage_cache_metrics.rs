//! A desktop turn over the WebSocket records the provider's reported prompt
//! cache usage and the context size of the last call, and the conversation
//! detail exposes both as `latestMetrics`. Writes the metrics to
//! `$CARGO_TARGET_TMPDIR/usage_cache_metrics.json`.
use crate::support;
use crate::support::signed::serve;

use std::{path::Path, time::Duration};

use axum::{routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use serde_json::{json, Value};
use tokio_tungstenite::{connect_async, tungstenite::Message};

async fn mock_completions(Json(_body): Json<Value>) -> String {
    let text = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "cached reply"}, "finish_reason": "stop"}],
    });
    let usage = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {
            "prompt_tokens": 1200,
            "completion_tokens": 30,
            "total_tokens": 1230,
            "prompt_tokens_details": {"cached_tokens": 1024},
        },
    });
    format!("data: {text}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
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

async fn run(home: &Path) -> Value {
    let mock = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config =
        rushdino_common::AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "cache-mock".to_owned(),
        name: "cache-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("cache-mock", "gpt-6.1-terra"));
    let mut credentials = rushdino_common::CredentialsConfig::default();
    credentials.profiles.insert(
        "cache-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    let base = serve(app).await;

    let updated: Value = reqwest::Client::new()
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"max_context_tokens": 262_000}}))
        .send()
        .await
        .expect("set context cap")
        .error_for_status()
        .expect("context cap accepted")
        .json()
        .await
        .expect("saved config");
    assert_eq!(updated["agent"]["max_context_tokens"], 262_000);
    chat_over_socket(&base, "desktop").await;

    let detail: Value = reqwest::get(format!("{base}/api/conversations/desktop"))
        .await
        .expect("get conversation")
        .json()
        .await
        .expect("conversation json");
    let metrics = detail["latestMetrics"].clone();
    assert_eq!(metrics["promptTokens"], 1200, "{metrics}");
    assert_eq!(metrics["cacheReadTokens"], 1024, "{metrics}");
    assert_eq!(metrics["contextTokens"], 1230, "{metrics}");
    assert_eq!(metrics["limitTokens"], 262_000, "{metrics}");
    let session: Value = reqwest::get(format!("{base}/api/sessions/desktop"))
        .await
        .expect("get session")
        .json()
        .await
        .expect("session json");
    assert_eq!(
        session["session"]["contextWindow"]["limitTokens"], 262_000,
        "{session}"
    );
    metrics
}

#[tokio::test]
async fn websocket_turn_reports_prompt_cache_and_context_usage() {
    let home = tempfile::tempdir().expect("temp home");
    let metrics = run(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("usage_cache_metrics.json");
    std::fs::write(&path, serde_json::to_string_pretty(&metrics).unwrap()).expect("write artifact");
}
