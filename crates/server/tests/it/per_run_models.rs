use std::{
    path::Path,
    sync::{Arc, Mutex},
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

type Captured = Arc<Mutex<Vec<Value>>>;

#[tokio::test]
async fn legacy_selection_migrates_to_background_without_changing_the_profile() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("config.toml");
    std::fs::write(
        &path,
        r#"default_profile_id = "local-owner"
[[profiles]]
id = "local-owner"
name = "Local owner"
provider_kind = "ollama"
auth_method = "none"
default_model = "owner-model"
base_url = "http://127.0.0.1:9"
"#,
    )
    .unwrap();
    let config = AppConfig::load_from_path(&path).unwrap();
    let base =
        serve(support::build_test_app(home.path(), config, CredentialsConfig::default()).await)
            .await;
    let client = reqwest::Client::new();
    let migrated: Value = client
        .get(format!("{base}/api/config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        migrated["background_model"],
        json!({"profile_id": "local-owner", "model": "owner-model"})
    );
    assert_eq!(migrated["profiles"][0]["default_model"], "owner-model");
    assert!(migrated.get("default_profile_id").is_none());
    let saved = client
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"tool_evaluation": false}}))
        .send()
        .await
        .unwrap();
    assert!(saved.status().is_success());
    let stored = std::fs::read_to_string(path).unwrap();
    assert!(!stored.contains("default_profile_id"));
    let malformed_home = tempfile::tempdir().unwrap();
    let mut malformed = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    malformed.background_model.as_mut().unwrap().model.clear();
    let malformed_base = serve(
        support::build_test_app(
            malformed_home.path(),
            malformed,
            CredentialsConfig::default(),
        )
        .await,
    )
    .await;
    let malformed_health: Value = client
        .get(format!("{malformed_base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(malformed_health["chat_ready"], true);
    assert_eq!(malformed_health["background_ready"], false);
    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("background_model_migration.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(
        artifact,
        serde_json::to_vec_pretty(&json!({"config": migrated, "storedConfig": stored, "malformedBackgroundHealth": malformed_health})).unwrap(),
    )
    .unwrap();
}

async fn openai(State(captured): State<Captured>, Json(body): Json<Value>) -> Response {
    captured.lock().unwrap().push(body.clone());
    if body["stream"] == true {
        let chunk = json!({"choices": [{"index": 0, "delta": {"content": "openai reply"}, "finish_reason": "stop"}]});
        return (
            [("content-type", "text/event-stream")],
            format!("data: {chunk}\n\ndata: [DONE]\n\n"),
        )
            .into_response();
    }
    Json(json!({"choices": [{"message": {"role": "assistant", "content": "openai reply"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}})).into_response()
}

async fn anthropic(State(captured): State<Captured>, Json(body): Json<Value>) -> Json<Value> {
    captured.lock().unwrap().push(body.clone());
    if body["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| {
            message["content"] == "delegate with this provider"
                || message["content"].as_array().is_some_and(|blocks| {
                    blocks
                        .iter()
                        .any(|block| block["text"] == "delegate with this provider")
                })
        })
    {
        return Json(
            json!({"content": [{"type": "tool_use", "id": "delegate-selected", "name": "delegate", "input": {"agent_name": "software-engineer", "task": "reply from the selected provider"}}], "stop_reason": "tool_use", "usage": {"input_tokens": 10, "output_tokens": 2}}),
        );
    }
    Json(
        json!({"content": [{"type": "text", "text": "anthropic reply"}], "stop_reason": "end_turn", "usage": {"input_tokens": 10, "output_tokens": 2}}),
    )
}

fn profile(id: &str, kind: Provider, model: &str, base: String) -> ProviderProfile {
    ProviderProfile {
        id: id.into(),
        name: id.into(),
        provider_kind: kind,
        auth_method: AuthMethod::ApiKey,
        default_model: model.into(),
        base_url: Some(base),
    }
}

#[tokio::test]
async fn disconnected_server_is_healthy_and_does_not_offer_a_fake_model() {
    let home = tempfile::tempdir().unwrap();
    let base = serve(
        support::build_test_app(
            home.path(),
            AppConfig::default(),
            CredentialsConfig::default(),
        )
        .await,
    )
    .await;
    let client = reqwest::Client::new();
    let health: Value = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["status"], "ok");
    assert_eq!(health["chat_ready"], false);
    assert_eq!(health["connection_required"], true);
    let profiles: Value = client
        .get(format!("{base}/api/profiles"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(profiles, json!([]));
    let config: Value = client
        .get(format!("{base}/api/config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(config.get("default_profile_id").is_none());
    assert!(config["background_model"].is_null());
}

#[tokio::test]
async fn selected_models_route_each_run_without_global_or_background_mutation() {
    let home = tempfile::tempdir().unwrap();
    let captured_openai: Captured = Arc::default();
    let captured_anthropic: Captured = Arc::default();
    let openai_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(openai))
            .with_state(captured_openai.clone()),
    )
    .await;
    let anthropic_base = serve(
        Router::new()
            .route("/v1/messages", post(anthropic))
            .with_state(captured_anthropic.clone()),
    )
    .await;
    let config = AppConfig {
        profiles: vec![
            profile(
                "openai-chat",
                Provider::OpenAI,
                "gpt-4.1-mini",
                format!("{openai_base}/v1"),
            ),
            profile(
                "anthropic-chat",
                Provider::Anthropic,
                "claude-sonnet-5",
                anthropic_base,
            ),
        ],
        ..Default::default()
    };
    let mut credentials = CredentialsConfig::default();
    for id in ["openai-chat", "anthropic-chat"] {
        credentials.profiles.insert(
            id.into(),
            ProfileSecrets {
                api_key: Some("fixture-only-key".into()),
                ..Default::default()
            },
        );
    }
    let base = serve(support::build_test_app(home.path(), config, credentials).await).await;
    let client = reqwest::Client::new();
    let before: Value = client
        .get(format!("{base}/api/config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut receipts = Vec::new();
    for (id, model, reply) in [
        ("openai-chat", "gpt-4.1", "openai reply"),
        ("anthropic-chat", "claude-sonnet-5", "anthropic reply"),
    ] {
        let response = client
            .post(format!("{base}/api/chat"))
            .json(&json!({"message": "route this turn", "profile_id": id, "model": model}))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert!(status.is_success(), "{status}: {body}");
        assert_eq!(body["content"], reply);
        receipts.push(body);
    }
    assert_eq!(
        captured_openai.lock().unwrap().last().unwrap()["model"],
        "gpt-4.1"
    );
    assert_eq!(
        captured_anthropic.lock().unwrap().last().unwrap()["model"],
        "claude-sonnet-5"
    );
    let (mut socket, _) = connect_async(base.replacen("http://", "ws://", 1) + "/api/ws/chat")
        .await
        .unwrap();
    socket
        .send(Message::Text(
            json!({"message": "switch back", "profile_id": "openai-chat", "model": "gpt-4.1-mini"})
                .to_string(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while let Some(frame) = socket.next().await {
            let frame = frame.unwrap();
            if let Message::Text(text) = frame {
                let event: Value = serde_json::from_str(&text).unwrap();
                assert_ne!(event["type"], "error", "{event}");
                if event["type"] == "assistant_message" {
                    return;
                }
            }
        }
        panic!("socket closed before completion");
    })
    .await
    .unwrap();
    socket.close(None).await.unwrap();
    assert_eq!(
        captured_openai.lock().unwrap().last().unwrap()["model"],
        "gpt-4.1-mini"
    );
    let after: Value = client
        .get(format!("{base}/api/config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(before, after);
    let health: Value = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["chat_ready"], true);
    assert_eq!(health["background_ready"], false);
    let before_delegate = captured_anthropic.lock().unwrap().len();
    let before_other = captured_openai.lock().unwrap().len();
    let delegated = client.post(format!("{base}/api/chat"))
        .json(&json!({"message": "delegate with this provider", "profile_id": "anthropic-chat", "model": "claude-sonnet-5"}))
        .send().await.unwrap();
    assert!(
        delegated.status().is_success(),
        "{}",
        delegated.text().await.unwrap()
    );
    assert_eq!(
        captured_anthropic.lock().unwrap().len() - before_delegate,
        3,
        "root, delegate and root completion must all reach the selected provider"
    );
    assert_eq!(
        captured_openai.lock().unwrap().len(),
        before_other,
        "delegate leaked to engine provider"
    );
    for selection in [
        json!({"profile_id": "missing-provider", "model": "gpt-4.1"}),
        json!({"profile_id": "openai-chat", "model": "missing-model"}),
    ] {
        let rejected = client
            .patch(format!("{base}/api/config"))
            .json(&json!({"background_model": selection}))
            .send()
            .await
            .unwrap();
        assert!(!rejected.status().is_success());
        let unchanged: Value = client
            .get(format!("{base}/api/config"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(before, unchanged);
    }
    let configured = client
        .patch(format!("{base}/api/config"))
        .json(&json!({"background_model": {"profile_id": "openai-chat", "model": "gpt-4.1"}}))
        .send()
        .await
        .unwrap();
    assert!(configured.status().is_success());
    let independent = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "use this provider's seed", "profile_id": "openai-chat"}))
        .send()
        .await
        .unwrap();
    assert!(independent.status().is_success());
    assert_eq!(
        captured_openai.lock().unwrap().last().unwrap()["model"],
        "gpt-4.1-mini"
    );
    let selected_background_health: Value = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(selected_background_health["background_ready"], true);
    let deleted = client
        .delete(format!("{base}/api/profiles/openai-chat"))
        .send()
        .await
        .unwrap();
    assert!(deleted.status().is_success());
    let cleared: Value = client
        .get(format!("{base}/api/config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cleared["background_model"].is_null());
    let artifact = json!({"httpReceipts": receipts, "openaiRequests": *captured_openai.lock().unwrap(), "anthropicRequests": *captured_anthropic.lock().unwrap(), "configUnchanged": before == after, "health": health, "selectedBackgroundHealth": selected_background_health, "deletedBackgroundCleared": true, "invalidBackgroundRejectedWithoutMutation": true});
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("per_run_models.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&artifact).unwrap()).unwrap();
    println!("per-run model artifact: {}", path.display());
}
