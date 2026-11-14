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

fn profile(id: &str, kind: Provider, base: String) -> ProviderProfile {
    ProviderProfile {
        id: id.into(),
        name: id.into(),
        provider_kind: kind,
        auth_method: AuthMethod::ApiKey,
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
    assert_eq!(health["provider"], "unavailable");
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
    assert_eq!(config["profiles"], json!([]));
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
            profile("openai-chat", Provider::OpenAI, format!("{openai_base}/v1")),
            profile("anthropic-chat", Provider::Anthropic, anthropic_base),
        ],
        chat_model_choice: Some(support::chat_on("openai-chat", "gpt-4.1-mini")),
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
    let independent = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "use the chat pick", "profile_id": "openai-chat"}))
        .send()
        .await
        .unwrap();
    assert!(independent.status().is_success());
    assert_eq!(
        captured_openai.lock().unwrap().last().unwrap()["model"],
        "gpt-4.1-mini"
    );
    let artifact = json!({"httpReceipts": receipts, "openaiRequests": *captured_openai.lock().unwrap(), "anthropicRequests": *captured_anthropic.lock().unwrap(), "configUnchanged": before == after, "health": health});
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("per_run_models.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&artifact).unwrap()).unwrap();
    println!("per-run model artifact: {}", path.display());
}

#[tokio::test]
async fn chat_model_choice_is_durable_shared_and_always_names_a_model() {
    use crate::support::signed::OwnedServer;
    let home = tempfile::tempdir().unwrap();
    let config = AppConfig {
        profiles: vec![profile(
            "local",
            Provider::OpenAI,
            "http://127.0.0.1:9/v1".into(),
        )],
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "local".into(),
        ProfileSecrets {
            api_key: Some("fixture-key".into()),
            ..Default::default()
        },
    );
    let app = Box::pin(support::build_test_app(
        home.path(),
        config,
        credentials.clone(),
    ))
    .await;
    let mut server = OwnedServer::start(app).await;
    let client = reqwest::Client::new();
    let choice = json!({"profile_id":"local", "model":"chosen-model"});
    let saved: Value = client
        .patch(format!("{}/api/config", server.base))
        .json(&json!({"chat_model_choice":choice}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved["chat_model_choice"], choice);
    assert!(
        saved["profiles"][0].get("default_model").is_none(),
        "{saved}"
    );
    for invalid in [
        json!({"profile_id":"removed", "model":"chosen-model"}),
        json!({"profile_id":"local", "model":"  "}),
        json!({"profile_id":"local", "model":null}),
        json!({"profile_id":"local"}),
    ] {
        let response = client
            .patch(format!("{}/api/config", server.base))
            .json(&json!({"chat_model_choice":invalid}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::BAD_REQUEST,
            "{invalid}"
        );
    }
    server.stop().await;
    let restored = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let app = Box::pin(support::build_test_app(home.path(), restored, credentials)).await;
    let mut reopened = OwnedServer::start(app).await;
    let fresh_client = reqwest::Client::new();
    let shared: Value = fresh_client
        .get(format!("{}/api/config", reopened.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shared["chat_model_choice"], choice);
    let unpicked = fresh_client
        .patch(format!("{}/api/config", reopened.base))
        .json(&json!({"chat_model_choice":{"profile_id":"local","model":null}}))
        .send()
        .await
        .unwrap();
    assert_eq!(unpicked.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(unpicked
        .text()
        .await
        .unwrap()
        .contains("Choose a chat model"));
    let on_disk: Value =
        serde_json::to_value(AppConfig::load_from_path(&home.path().join("config.toml")).unwrap())
            .unwrap();
    assert_eq!(on_disk["chat_model_choice"], choice);
    fresh_client
        .delete(format!("{}/api/profiles/local", reopened.base))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let cleared: Value = fresh_client
        .get(format!("{}/api/config", reopened.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["chat_model_choice"], Value::Null);
    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chat_model_choice.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(artifact, serde_json::to_vec_pretty(&json!({"restoredChoice": shared["chat_model_choice"], "keptAfterModellessPick": on_disk["chat_model_choice"], "deletedProfileCleared": cleared["chat_model_choice"]})).unwrap()).unwrap();
    reopened.stop().await;
}

/// Without a TypeSafe key, `auto` runs as `manual`; Main uses its default model unless a request
/// supplies an explicit override, which does not change later requests.
#[tokio::test]
async fn runs_without_a_model_use_main_default_and_auto_needs_a_key() {
    let home = tempfile::tempdir().unwrap();
    let captured: Captured = Arc::default();
    let openai_base = serve(
        Router::new()
            .merge(support::responses_mock::routes(post(openai)))
            .with_state(captured.clone()),
    )
    .await;
    let mut config = AppConfig {
        profiles: vec![profile(
            "openai-chat",
            Provider::OpenAI,
            format!("{openai_base}/v1"),
        )],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "openai-chat".into(),
            model: "gpt-6.1-terra".into(),
        }),
        ..Default::default()
    };
    config.agent.model_selection = rushdino_common::config::ModelSelection::Auto;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "openai-chat".into(),
        ProfileSecrets {
            api_key: Some("fixture-only-key".into()),
            ..Default::default()
        },
    );
    let base = serve(support::build_test_app(home.path(), config, credentials).await).await;
    let client = reqwest::Client::new();
    let mut evidence = Vec::new();

    let shown: Value = client
        .get(format!("{base}/api/config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shown["agent"]["model_selection"], "auto");
    assert_eq!(shown["agent"]["effective_model_selection"], "manual");
    assert_eq!(shown["agent"]["typesafe_key_set"], false);

    let refused = client
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"model_selection": "auto"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(refused.text().await.unwrap().contains("TypeSafe"));

    for (case, body, expected) in [
        (
            "no profile, no model",
            json!({"message": "hi"}),
            "gpt-6.1-terra",
        ),
        (
            "profile only",
            json!({"message": "hi", "profile_id": "openai-chat"}),
            "gpt-6.1-terra",
        ),
        (
            "explicit model",
            json!({"message": "hi", "profile_id": "openai-chat", "model": "gpt-4.1-mini"}),
            "gpt-4.1-mini",
        ),
    ] {
        let response = client
            .post(format!("{base}/api/chat"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success(), "{case}");
        let model = captured.lock().unwrap().last().unwrap()["model"].clone();
        evidence.push(json!({"case": case, "model": model}));
        assert_eq!(model, expected, "{case}");
    }

    client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "hi"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let model = captured.lock().unwrap().last().unwrap()["model"].clone();
    evidence.push(json!({"case": "after explicit request override", "model": model}));
    assert_eq!(model, "gpt-6.1-terra");

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("main_model_resolution.json");
    std::fs::write(path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
}

/// A profile has no model of its own: a run on one Main chat never picked a model for names
/// none, so it is refused with what to do, while the picked profile still runs.
#[tokio::test]
async fn a_run_on_a_profile_with_no_chat_model_asks_to_choose_one() {
    let home = tempfile::tempdir().unwrap();
    let captured: Captured = Arc::default();
    let openai_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(openai))
            .with_state(captured.clone()),
    )
    .await;
    let config = AppConfig {
        profiles: vec![
            profile("picked", Provider::OpenAI, format!("{openai_base}/v1")),
            profile("unpicked", Provider::OpenAI, format!("{openai_base}/v1")),
        ],
        chat_model_choice: Some(support::chat_on("picked", "gpt-4.1")),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig::default();
    for id in ["picked", "unpicked"] {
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

    let refused = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "hi", "profile_id": "unpicked"}))
        .send()
        .await
        .unwrap();
    let status = refused.status();
    let body = refused.text().await.unwrap();
    assert!(!status.is_success(), "{status}: {body}");
    assert!(
        body.contains("Set a model for unpicked with `rushdino configure --model` first"),
        "{body}"
    );
    assert!(
        captured.lock().unwrap().is_empty(),
        "nothing reached the provider"
    );

    let named = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "hi", "profile_id": "unpicked", "model": "gpt-4.1-mini"}))
        .send()
        .await
        .unwrap();
    assert!(
        named.status().is_success(),
        "{}",
        named.text().await.unwrap()
    );
    assert_eq!(
        captured.lock().unwrap().last().unwrap()["model"],
        "gpt-4.1-mini"
    );
}
