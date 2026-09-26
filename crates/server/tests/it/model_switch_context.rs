//! Switching models keeps the conversation and sends the new model only the
//! system prompt plus the last 8 exchanges. Writes the captured payload sizes
//! to `$CARGO_TARGET_TMPDIR/model_switch_context.json`.
use crate::support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::{json, Value};
use tokio::net::TcpListener;

type Captured = Arc<Mutex<Vec<Value>>>;

async fn mock_completions(State(captured): State<Captured>, Json(body): Json<Value>) -> String {
    let reply = {
        let mut requests = captured.lock().unwrap();
        requests.push(body);
        format!("reply {}", requests.len())
    };
    let chunk = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": reply}, "finish_reason": "stop"}],
    });
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

fn profile(id: &str, model: &str, base_url: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: model.to_owned(),
        base_url: Some(base_url.to_owned()),
    }
}

async fn chat(client: &reqwest::Client, base: &str, text: &str) {
    // /api/chat allows a burst of 10, then 2 per second.
    for _ in 0..20 {
        let response = client
            .post(format!("{base}/api/chat"))
            .json(&json!({ "message": text }))
            .send()
            .await
            .expect("send chat");
        let status = response.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            continue;
        }
        let body = response.text().await.unwrap_or_default();
        assert!(status.is_success(), "chat failed: {status} {body}");
        return;
    }
    panic!("chat stayed rate limited");
}

fn user_texts(request: &Value) -> Vec<String> {
    request["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_str().map(str::to_owned))
        .collect()
}

async fn stored_message_count(client: &reqwest::Client, base: &str) -> usize {
    let session: Value = client
        .get(format!("{base}/api/sessions/desktop"))
        .send()
        .await
        .expect("get session")
        .json()
        .await
        .expect("session json");
    session["messages"].as_array().expect("messages").len()
}

async fn run(home: &Path) -> Value {
    let captured: Captured = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(captured.clone()),
    )
    .await;
    let app = support::create_test_app(
        home,
        vec![
            profile("model-a", "model-a", &mock),
            profile("model-b", "model-b", &mock),
        ],
    )
    .await;
    let base = serve(app).await;
    let client = reqwest::Client::new();

    for i in 1..=10 {
        chat(&client, &base, &format!("question {i}")).await;
    }
    let before_switch = captured.lock().unwrap().last().cloned().expect("request");
    assert_eq!(user_texts(&before_switch).len(), 10);

    let response = client
        .patch(format!("{base}/api/config"))
        .json(&json!({ "default_profile_id": "model-b" }))
        .send()
        .await
        .expect("switch model");
    assert!(response.status().is_success());

    chat(&client, &base, "question 11").await;
    let first_after = captured.lock().unwrap().last().cloned().expect("request");
    assert_eq!(first_after["model"], "model-b");
    let first_role = first_after["messages"][0]["role"].as_str();
    assert!(
        matches!(first_role, Some("system" | "developer")),
        "system prompt leads the request, got {first_role:?}"
    );
    let users = user_texts(&first_after);
    assert_eq!(
        users,
        (3..=11)
            .map(|i| format!("question {i}"))
            .collect::<Vec<_>>(),
        "new model sees the last 8 exchanges plus the new question"
    );

    chat(&client, &base, "question 12").await;
    let second_after = captured.lock().unwrap().last().cloned().expect("request");
    assert_eq!(
        user_texts(&second_after).first().map(String::as_str),
        Some("question 3"),
        "the window grows from the switch point instead of sliding"
    );
    assert_eq!(user_texts(&second_after).len(), 10);

    let stored = stored_message_count(&client, &base).await;
    assert_eq!(stored, 24, "the full transcript stays in one conversation");

    json!({
        "before_switch_user_turns": user_texts(&before_switch).len(),
        "first_after_switch_messages": first_after["messages"].as_array().map(Vec::len),
        "first_after_switch_user_turns": users,
        "second_after_switch_user_turns": user_texts(&second_after).len(),
        "stored_messages": stored,
    })
}

#[tokio::test]
async fn model_switch_keeps_conversation_and_sends_recent_exchanges() {
    let home = tempfile::tempdir().expect("temp home");
    let artifact = run(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("model_switch_context.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
