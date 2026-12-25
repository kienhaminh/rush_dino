//! Switching models keeps the conversation and sends the new model only the
//! system prompt plus the last 8 exchanges. Writes the captured payload sizes
//! to `$CARGO_TARGET_TMPDIR/model_switch_context.json`.
use crate::support;
use crate::support::signed::serve;

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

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

fn profile(id: &str, base_url: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{base_url}/v1")),
    }
}

async fn chat(client: &reqwest::Client, base: &str, text: &str, profile: &str) {
    // /api/chat allows a burst of 10, then 2 per second.
    for _ in 0..20 {
        let response = client
            .post(format!("{base}/api/chat"))
            .json(&json!({ "message": text, "profile_id": profile, "model": profile }))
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
        .filter(|m| m["role"] == "user" && !support::is_runtime_context(m))
        .filter(|m| {
            !m["content"]
                .as_str()
                .is_some_and(|c| c.starts_with("Teammate roster"))
        })
        .filter_map(|m| {
            m["content"]
                .as_str()
                .map(|content| support::tool_llm::strip_sent_header(content).to_owned())
        })
        .collect()
}

async fn stored_message_count(client: &reqwest::Client, base: &str) -> usize {
    let session: Value = client
        .get(format!("{base}/api/conversations/desktop/summary"))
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
            .merge(support::responses_mock::routes(post(mock_completions)))
            .with_state(captured.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![
        ProviderProfile {
            id: "main-openai".into(),
            name: "Main OpenAI".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: Some(format!("{mock}/v1")),
        },
        profile("model-a", &mock),
        profile("model-b", &mock),
    ];
    config.chat_model_choice = Some(support::chat_on("main-openai", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig::default();
    for id in ["main-openai", "model-a", "model-b"] {
        credentials.profiles.insert(
            id.into(),
            ProfileSecrets {
                access_token: Some("main-openai-test-key".into()),
                ..Default::default()
            },
        );
    }
    let app = support::build_test_app(home, config, credentials).await;
    let base = serve(app).await;
    let client = reqwest::Client::new();

    for i in 1..=10 {
        chat(&client, &base, &format!("question {i}"), "model-a").await;
    }
    let before_switch = captured.lock().unwrap().last().cloned().expect("request");
    assert_eq!(user_texts(&before_switch).len(), 10);

    chat(&client, &base, "question 11", "model-b").await;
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

    chat(&client, &base, "question 12", "model-b").await;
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
