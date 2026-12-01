//! Failure cases: a deleted profile's key keeps a provider connected; an OpenRouter key is
//! sent to OpenAI because it starts with `sk-`.
use std::collections::HashMap;

use axum::{Json, Router, http::HeaderMap, routing::post};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::{Value, json};

use crate::support::{self, server::write_artifact, signed::serve};

fn key(api_key: &str) -> ProfileSecrets {
    ProfileSecrets {
        api_key: Some(api_key.into()),
        ..Default::default()
    }
}

async fn openai_chat(headers: HeaderMap, Json(body): Json<Value>) -> String {
    assert_eq!(headers["authorization"], "Bearer fixture-openai-key");
    let model = body["model"].as_str().unwrap_or_default();
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("openai:{model}")}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn router_chat(headers: HeaderMap, Json(body): Json<Value>) -> String {
    assert_eq!(headers["authorization"], "Bearer sk-or-v1-router-key");
    let model = body["model"].as_str().unwrap_or_default();
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("router:{model}")}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn get(base: &str, path: &str) -> Value {
    reqwest::get(format!("{base}{path}"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn provider_secrets_come_only_from_profiles_of_that_provider() {
    let orphan_home = tempfile::tempdir().unwrap();
    let orphan = serve(
        support::build_test_app(
            orphan_home.path(),
            AppConfig::default(),
            CredentialsConfig {
                profiles: HashMap::from([("deleted".into(), key("sk-proj-deleted-profile"))]),
                ..Default::default()
            },
        )
        .await,
    )
    .await;
    let orphan_profiles = get(&orphan, "/api/profiles").await;
    let orphan_health = get(&orphan, "/healthz").await;
    assert_eq!(orphan_profiles, json!([]));
    assert_eq!(orphan_health["chat_ready"], false);

    let router_home = tempfile::tempdir().unwrap();
    let main_upstream =
        serve(Router::new().merge(crate::support::responses_mock::routes(post(openai_chat)))).await;
    let router_upstream = serve(Router::new()
        .route("/api/v1/chat/completions", post(router_chat))
        .route("/api/v1/models", axum::routing::get(|| async {
            Json(json!({"data":[{"id":"openrouter/auto", "name":"Router Auto", "context_length":128000,
                "pricing":{"prompt":"0", "completion":"0"},
                "architecture":{"input_modalities":["text"], "output_modalities":["text"]}}]}))
        }))).await;
    let router_config = AppConfig {
        profiles: vec![
            ProviderProfile {
                id: "main-openai".into(),
                name: "Main OpenAI".into(),
                provider_kind: Provider::OpenAI,
                auth_method: AuthMethod::OAuth,
                base_url: Some(format!("{main_upstream}/v1")),
            },
            ProviderProfile {
                id: "router".into(),
                name: "OpenRouter".into(),
                provider_kind: Provider::OpenRouter,
                auth_method: AuthMethod::ApiKey,
                base_url: Some(format!("{router_upstream}/api/v1")),
            },
        ],
        chat_model_choice: Some(crate::support::chat_on("main-openai", "gpt-6.1-terra")),
        ..AppConfig::default()
    };
    let mut profile_secrets = HashMap::new();
    profile_secrets.insert(
        "main-openai".into(),
        ProfileSecrets {
            access_token: Some("fixture-openai-key".into()),
            ..Default::default()
        },
    );
    profile_secrets.insert("router".into(), key("sk-or-v1-router-key"));
    let router = serve(
        support::build_test_app(
            router_home.path(),
            router_config,
            CredentialsConfig {
                profiles: profile_secrets,
                ..Default::default()
            },
        )
        .await,
    )
    .await;
    let router_health = get(&router, "/healthz").await;
    assert_eq!(router_health["provider"], "openai", "{router_health}");
    assert_eq!(router_health["effective_profile_id"], "main-openai");
    let client = reqwest::Client::new();
    for (profile_id, model, expected) in [
        ("main-openai", "gpt-6.1-terra", "openai:gpt-6.1-terra"),
        ("router", "openrouter/auto", "router:openrouter/auto"),
    ] {
        let response = client
            .post(format!("{router}/api/chat"))
            .json(&json!({"message":"probe", "profile_id":profile_id, "model":model}))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let reply: Value = response.json().await.unwrap();
        assert!(status.is_success(), "{profile_id}: {status}: {reply}");
        assert_eq!(reply["content"], expected);
    }

    write_artifact(
        "provider_secrets.json",
        &json!({
            "deletedProfile": {"profiles": orphan_profiles, "health": orphan_health},
            "openRouterKey": {"health": router_health},
        }),
    );
}
