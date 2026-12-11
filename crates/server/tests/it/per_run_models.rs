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
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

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

/// Anthropic sign-in always streams, so a streamed request gets `message` as stream events.
fn anthropic_reply(stream: bool, message: Value) -> Response {
    if !stream {
        return Json(message).into_response();
    }
    let mut events = vec![json!({"type": "message_start", "message": {"usage": message["usage"]}})];
    for (index, block) in message["content"].as_array().unwrap().iter().enumerate() {
        if block["type"] == "text" {
            events.push(json!({"type": "content_block_start", "index": index, "content_block": {"type": "text", "text": ""}}));
            events.push(json!({"type": "content_block_delta", "index": index, "delta": {"type": "text_delta", "text": block["text"]}}));
        } else {
            events.push(json!({"type": "content_block_start", "index": index, "content_block": {"type": "tool_use", "id": block["id"], "name": block["name"], "input": {}}}));
            events.push(json!({"type": "content_block_delta", "index": index, "delta": {"type": "input_json_delta", "partial_json": block["input"].to_string()}}));
        }
        events.push(json!({"type": "content_block_stop", "index": index}));
    }
    events.push(json!({"type": "message_delta", "delta": {"stop_reason": message["stop_reason"]}, "usage": {"output_tokens": 2}}));
    events.push(json!({"type": "message_stop"}));
    let body: String = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    ([("content-type", "text/event-stream")], body).into_response()
}

async fn anthropic(State(captured): State<Captured>, Json(body): Json<Value>) -> Response {
    captured.lock().unwrap().push(body.clone());
    let stream = body["stream"] == true;
    if body["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .is_some_and(|message| {
            let asked = |text: &Value| {
                text.as_str().is_some_and(|text| {
                    support::tool_llm::strip_sent_header(text) == "message with this provider"
                })
            };
            asked(&message["content"])
                || message["content"]
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().any(|block| asked(&block["text"])))
        })
    {
        return anthropic_reply(
            stream,
            json!({"content": [{"type": "tool_use", "id": "message-selected", "name": "message_agent", "input": {"to": "software-engineer", "content": "reply from the selected provider"}}], "stop_reason": "tool_use", "usage": {"input_tokens": 10, "output_tokens": 2}}),
        );
    }
    anthropic_reply(
        stream,
        json!({"content": [{"type": "text", "text": "anthropic reply"}], "stop_reason": "end_turn", "usage": {"input_tokens": 10, "output_tokens": 2}}),
    )
}

fn profile(id: &str, kind: Provider, base: String) -> ProviderProfile {
    ProviderProfile {
        id: id.into(),
        name: id.into(),
        // OpenAI and Anthropic stand-ins are loopback sign-in profiles; the rest use keys.
        auth_method: if kind.signs_in_only() {
            AuthMethod::OAuth
        } else {
            AuthMethod::ApiKey
        },
        provider_kind: kind,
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
                access_token: Some("fixture-only-key".into()),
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
    support::signed::Signed::new(base.clone(), "fixture")
        .turn_with(
            "desktop",
            "switch back",
            json!({"profileId":"openai-chat","model":"gpt-4.1-mini"}),
        )
        .await;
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
    let before_message = captured_anthropic.lock().unwrap().len();
    let before_other = captured_openai.lock().unwrap().len();
    let delegated = client.post(format!("{base}/api/chat"))
        .json(&json!({"message": "message with this provider", "profile_id": "anthropic-chat", "model": "claude-sonnet-5"}))
        .send().await.unwrap();
    assert!(
        delegated.status().is_success(),
        "{}",
        delegated.text().await.unwrap()
    );
    let reached = support::eventually(
        || async { captured_anthropic.lock().unwrap().len() - before_message },
        |count| *count >= 4,
    )
    .await;
    assert_eq!(
        reached,
        4,
        "root call, enqueue reply, inbox teammate, and Main wake synthesis must all reach the selected provider"
    );
    assert_eq!(
        captured_openai.lock().unwrap().len(),
        before_other,
        "teammate message or wake-up leaked to engine provider"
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
            access_token: Some("fixture-key".into()),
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

/// Without a TypeSafe key, Main uses its harness default model unless a request
/// supplies an explicit override, which does not change later requests.
#[tokio::test]
async fn runs_without_a_model_use_harness_default_without_a_typesafe_key() {
    let home = tempfile::tempdir().unwrap();
    let captured: Captured = Arc::default();
    let openai_base = serve(
        Router::new()
            .merge(support::responses_mock::routes(post(openai)))
            .with_state(captured.clone()),
    )
    .await;
    let config = AppConfig {
        profiles: vec![profile(
            "openai-chat",
            Provider::OpenAI,
            format!("{openai_base}/v1"),
        )],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "openai-chat".into(),
            model: "gpt-6.2-sol".into(),
        }),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "openai-chat".into(),
        ProfileSecrets {
            api_key: Some("fixture-only-key".into()),
            access_token: Some("fixture-only-key".into()),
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
    assert_eq!(shown["agent"]["typesafe_key_set"], false);

    for (case, body, expected) in [
        (
            "no profile, no model",
            json!({"message": "hi"}),
            "gpt-6.2-sol",
        ),
        (
            "profile only",
            json!({"message": "hi", "profile_id": "openai-chat"}),
            "gpt-6.2-sol",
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
    assert_eq!(model, "gpt-6.2-sol");

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("main_model_resolution.json");
    std::fs::write(path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
}

/// OpenAI and Anthropic connections can use their flagship harness defaults (`gpt-6.3-astra` and
/// `claude-opus-5-5`); other unpicked providers still need an explicit model. Neither connection
/// may inherit the picked profile's model.
#[tokio::test]
async fn unpicked_profiles_use_only_their_provider_default_or_an_explicit_model() {
    let home = tempfile::tempdir().unwrap();
    let captured: Captured = Arc::default();
    let openai_base = serve(
        Router::new()
            .route("/v1/messages", post(anthropic))
            .merge(support::responses_mock::routes(post(openai)))
            .with_state(captured.clone()),
    )
    .await;
    let config = AppConfig {
        profiles: vec![
            profile("picked", Provider::OpenAI, format!("{openai_base}/v1")),
            profile(
                "unpicked",
                Provider::OpenRouter,
                format!("{openai_base}/v1"),
            ),
            profile("new-anthropic", Provider::Anthropic, openai_base.clone()),
            profile("new-openai", Provider::OpenAI, format!("{openai_base}/v1")),
        ],
        chat_model_choice: Some(support::chat_on("picked", "gpt-4.1")),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig::default();
    for id in ["picked", "unpicked", "new-anthropic", "new-openai"] {
        credentials.profiles.insert(
            id.into(),
            ProfileSecrets {
                api_key: Some("fixture-only-key".into()),
                access_token: Some("fixture-only-key".into()),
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

    for (request, expected_model) in [
        (
            json!({"message": "hi", "profile_id": "new-openai"}),
            "gpt-6.3-astra",
        ),
        (
            json!({"message": "hi", "profile_id": "new-openai", "model": "gpt-4.1-mini"}),
            "gpt-4.1-mini",
        ),
        (
            json!({"message": "hi", "profile_id": "new-anthropic"}),
            "claude-opus-5-5",
        ),
        (
            json!({"message": "hi", "profile_id": "new-anthropic", "model": "claude-sonnet-4-5"}),
            "claude-sonnet-4-5",
        ),
    ] {
        let response = client
            .post(format!("{base}/api/chat"))
            .json(&request)
            .send()
            .await
            .unwrap();
        assert!(
            response.status().is_success(),
            "{request}: {}",
            response.text().await.unwrap()
        );
        assert_eq!(
            captured.lock().unwrap().last().unwrap()["model"],
            expected_model
        );
    }
}
