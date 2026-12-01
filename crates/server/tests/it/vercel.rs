use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::{Value, json};

use crate::support::{self, signed::serve};

const KEY: &str = "vck-vercel-fixture-key";

async fn main_completions(Json(body): Json<Value>) -> String {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("main:{}", body["model"])}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

type Upstream = std::sync::Arc<std::sync::Mutex<StatusCode>>;

async fn completions(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    assert_eq!(headers["authorization"], format!("Bearer {KEY}"));
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("completions:{}", body["model"].as_str().unwrap())}, "finish_reason": "stop"}]});
    (
        [("content-type", "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
        .into_response()
}

async fn models(State(status): State<Upstream>) -> Response {
    let body = json!({"object": "list", "data": [
        {"id": "anthropic/claude-sonnet-5", "object": "model", "owned_by": "anthropic", "name": "Claude Sonnet 5", "description": "Balanced model", "context_window": 200000, "type": "language", "tags": ["reasoning", "tool-use"], "pricing": {"input": "0.000003", "output": "0.000015"}},
        {"id": "alibaba/qwen-free", "object": "model", "owned_by": "alibaba", "name": "Qwen Free", "context_window": 40960, "type": "language", "pricing": {"input": "0", "output": "0"}},
        {"id": "openai/text-embedding-4", "object": "model", "owned_by": "openai", "type": "embedding", "pricing": {"input": "0.00000002"}},
        {"id": "bfl/flux-3", "object": "model", "owned_by": "bfl", "type": "image"}
    ]});
    (*status.lock().unwrap(), Json(body)).into_response()
}

async fn create(client: &reqwest::Client, base: &str, payload: Value) -> reqwest::Response {
    client
        .post(format!("{base}/api/profiles"))
        .json(&payload)
        .send()
        .await
        .unwrap()
}

fn profile(auth: &str, base_url: String) -> Value {
    json!({"name": "Vercel", "provider_kind": "vercel", "auth_method": auth, "base_url": base_url, "api_key": KEY})
}

async fn listed(client: &reqwest::Client, url: &str) -> (String, Vec<Value>) {
    let response = client
        .get(url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let source = response.headers()["x-rushdino-model-source"]
        .to_str()
        .unwrap()
        .to_owned();
    (source, response.json::<Vec<Value>>().await.unwrap())
}

// Failure cases: non-key auth or unsafe base URLs admitted, embedding or image models listed,
// free models unmarked, chat sent anywhere but {base}/chat/completions with the bearer key,
// an outage losing the last good list, the key on disk outside credentials.toml.
#[tokio::test]
async fn gateway_profile_lists_language_models_and_chats_through_completions() {
    let home = tempfile::tempdir().unwrap();
    let status: Upstream = std::sync::Arc::new(std::sync::Mutex::new(StatusCode::OK));
    let upstream = serve(
        Router::new()
            .route("/v1/models", get(models))
            .route("/v1/chat/completions", post(completions))
            .with_state(status.clone()),
    )
    .await;
    let main_upstream = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            main_completions,
        ))),
    )
    .await;
    let config = AppConfig {
        profiles: vec![ProviderProfile {
            id: "main-openai".into(),
            name: "Main OpenAI".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: Some(format!("{main_upstream}/v1")),
        }],
        chat_model_choice: Some(support::chat_on("main-openai", "gpt-6.1-terra")),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "main-openai".into(),
        ProfileSecrets {
            access_token: Some("main-openai-test-key".into()),
            ..Default::default()
        },
    );
    let base = serve(support::build_test_app(home.path(), config, credentials).await).await;
    let client = reqwest::Client::new();

    for (auth, base_url) in [
        ("oauth", format!("{upstream}/v1")),
        ("none", format!("{upstream}/v1")),
        ("apikey", "ftp://ai-gateway.vercel.sh/v1".to_owned()),
        ("apikey", format!("{upstream}/v1?team=x")),
    ] {
        let response = create(&client, &base, profile(auth, base_url)).await;
        assert!(!response.status().is_success(), "{auth} should be refused");
    }

    let created: Value = create(&client, &base, profile("apikey", format!("{upstream}/v1/")))
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap();
    let models_url = format!("{base}/api/providers/{id}/models");
    let verify_url = format!("{base}/api/providers/{id}/verify");

    let (source, live) = listed(&client, &models_url).await;
    assert_eq!(source, "vercel_api");
    let ids: Vec<&str> = live.iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["anthropic/claude-sonnet-5", "alibaba/qwen-free"]);
    assert_eq!(live[0]["name"], "Claude Sonnet 5");
    assert_eq!(live[0]["context_window"], 200000);
    assert_eq!(live[0]["is_reasoning"], true);
    assert_eq!(live[0]["is_free"], false);
    assert_eq!(live[1]["is_free"], true);

    let reply: Value = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"profile_id": id, "model": "alibaba/qwen-free", "message": "Reply with the model name"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["content"], "completions:alibaba/qwen-free");

    *status.lock().unwrap() = StatusCode::SERVICE_UNAVAILABLE;
    client
        .get(&verify_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (source, cached) = listed(&client, &models_url).await;
    assert_eq!(source, "cached_catalog");
    assert_eq!(cached.len(), 2);

    let bad_auth = client
        .put(format!("{base}/api/profiles/{id}"))
        .json(&json!({"name": "Vercel", "auth_method": "oauth", "base_url": format!("{upstream}/v1")}))
        .send()
        .await
        .unwrap();
    assert!(!bad_auth.status().is_success());

    let config = std::fs::read_to_string(home.path().join("config.toml")).unwrap();
    assert!(config.contains("provider_kind = \"vercel\""));
    assert!(!config.contains(KEY));
    assert!(
        std::fs::read_to_string(home.path().join("credentials.toml"))
            .unwrap()
            .contains(KEY)
    );
}
