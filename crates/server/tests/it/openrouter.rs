use std::{
    path::Path,
    sync::{Arc, Mutex},
};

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

type Catalog = Arc<Mutex<(StatusCode, Value, usize)>>;

async fn models(State(state): State<Catalog>) -> Response {
    let mut state = state.lock().unwrap();
    state.2 += 1;
    (state.0, Json(state.1.clone())).into_response()
}

fn fixture(id: &str) -> Value {
    json!({"data": [{"id": id, "name": "Fixture reasoning model", "description": "Catalog fixture", "context_length": 131072, "supported_parameters": ["tools", "reasoning"], "architecture": {"output_modalities": ["text"]}}, {"id": "image/only", "architecture": {"output_modalities": ["image"]}}]})
}

async fn main_reply(Json(body): Json<Value>) -> String {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("main:{}", body["model"])}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn chat(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    assert_eq!(
        headers["authorization"],
        "Bearer sk-or-v1-fixture-openrouter-key"
    );
    assert!(body.get("max_completion_tokens").is_none());
    assert!(body.get("store").is_none());
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": body["model"]}, "finish_reason": "stop"}]});
    (
        [("content-type", "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
        .into_response()
}

async fn create(
    client: &reqwest::Client,
    base: &str,
    upstream: &str,
    auth: &str,
) -> reqwest::Response {
    client.post(format!("{base}/api/profiles")).json(&json!({"name": "OpenRouter fixture", "provider_kind": "openrouter", "auth_method": auth, "base_url": format!("{upstream}/api/v1"), "api_key": "sk-or-v1-fixture-openrouter-key"})).send().await.unwrap()
}

// Failure cases: unsupported auth, stale/partial catalogs, loss after restart,
// namespaces rejected by model admission, and secrets persisted in the cache.
#[tokio::test]
async fn sync_catalog_select_model_and_keep_last_good_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let catalog: Catalog = Arc::new(Mutex::new((StatusCode::OK, fixture("vendor/model-a"), 0)));
    let upstream = serve(
        Router::new()
            .route("/api/v1/models", get(models))
            .route("/api/v1/chat/completions", post(chat))
            .with_state(catalog.clone()),
    )
    .await;
    let main_upstream =
        serve(Router::new().merge(crate::support::responses_mock::routes(post(main_reply)))).await;
    let main_profile = ProviderProfile {
        id: "main-openai".into(),
        name: "Main OpenAI".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{main_upstream}/v1")),
    };
    let config = AppConfig {
        profiles: vec![main_profile],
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
    for auth in ["oauth", "none"] {
        assert!(
            !create(&client, &base, &upstream, auth)
                .await
                .status()
                .is_success()
        );
    }
    let response = create(&client, &base, &upstream, "apikey").await;
    assert!(
        response.status().is_success(),
        "{}",
        response.text().await.unwrap()
    );
    let profile: Value = response.json().await.unwrap();
    let id = profile["id"].as_str().unwrap();
    let listed: Value = client
        .get(format!("{base}/api/profiles"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        listed.as_array().unwrap().len(),
        2,
        "OpenRouter keys must not produce an OpenAI profile: {listed}"
    );
    assert!(listed.as_array().unwrap().iter().any(|p| p["id"] == id));
    let models_url = format!("{base}/api/providers/{id}/models");
    let response = client.get(&models_url).send().await.unwrap();
    assert!(response.status().is_success());
    assert_eq!(
        response.headers()["x-rushdino-model-source"],
        "openrouter_api"
    );
    assert_eq!(response.headers()["x-rushdino-remote-verified"], "false");
    let first: Value = response.json().await.unwrap();
    assert_eq!(first.as_array().unwrap().len(), 1);
    assert_eq!(first[0]["id"], "vendor/model-a");
    assert_eq!(first[0]["context_window"], 131072);
    assert_eq!(first[0]["is_reasoning"], true);
    client
        .get(&models_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(catalog.lock().unwrap().2, 1);
    let reply: Value = client.post(format!("{base}/api/chat")).json(&json!({"profile_id": id, "model": "vendor/model-a", "message": "Reply with the model name"})).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(reply["content"], "vendor/model-a");
    let invalid = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"profile_id": id, "model": "vendor/unknown", "message": "Reply"}))
        .send()
        .await
        .unwrap();
    assert!(!invalid.status().is_success());
    let bad_auth = client.put(format!("{base}/api/profiles/{id}")).json(&json!({"name": "OpenRouter", "auth_method": "oauth", "base_url": format!("{upstream}/api/v1")})).send().await.unwrap();
    assert!(!bad_auth.status().is_success());
    let verify_url = format!("{base}/api/providers/{id}/verify");
    catalog.lock().unwrap().1 = fixture("vendor/model-b");
    client
        .get(&verify_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let updated: Value = client
        .get(&models_url)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(updated[0]["id"], "vendor/model-b");
    for invalid_catalog in [json!({"data": []}), json!({"error": "malformed catalog"})] {
        catalog.lock().unwrap().1 = invalid_catalog;
        client
            .get(&verify_url)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let preserved: Value = client
            .get(&models_url)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(preserved, updated);
    }
    catalog.lock().unwrap().0 = StatusCode::SERVICE_UNAVAILABLE;
    client
        .get(&verify_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let response = client.get(&models_url).send().await.unwrap();
    assert_eq!(
        response.headers()["x-rushdino-model-source"],
        "cached_catalog"
    );
    assert_eq!(response.json::<Value>().await.unwrap(), updated);
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let credentials =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    for entry in std::fs::read_dir(home.path().join("model-catalogs")).unwrap() {
        let path = entry.unwrap().path();
        let mut snapshot: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        snapshot["synced_at"] = json!(0);
        std::fs::write(path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    }
    let restarted = serve(support::build_test_app(home.path(), config, credentials).await).await;
    let cached: Value = client
        .get(format!("{restarted}/api/providers/{id}/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cached, updated);
    let cache_dir = home.path().join("model-catalogs");
    for entry in std::fs::read_dir(cache_dir).unwrap() {
        let bytes = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        assert!(!bytes.contains("sk-or-v1-fixture-openrouter-key"));
    }
    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("openrouter-sync.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(artifact, serde_json::to_vec_pretty(&json!({"initial":first,"updated":updated,"afterRestart":cached,"remoteRequests":catalog.lock().unwrap().2})).unwrap()).unwrap();
}

#[tokio::test]
async fn startup_syncs_configured_profiles_without_a_model_list_request() {
    let home = tempfile::tempdir().unwrap();
    let catalog: Catalog = Arc::new(Mutex::new((
        StatusCode::OK,
        fixture("vendor/startup-model"),
        0,
    )));
    let upstream = serve(
        Router::new()
            .route("/api/v1/models", get(models))
            .with_state(catalog.clone()),
    )
    .await;
    let profile = serde_json::from_value(json!({"id":"startup-router", "name":"OpenRouter", "provider_kind":"openrouter", "auth_method":"apikey", "base_url":format!("{upstream}/api/v1")})).unwrap();
    let config = AppConfig {
        profiles: vec![profile],
        ..AppConfig::default()
    };
    let (_app, _state) =
        support::build_test_app_with_state(home.path(), config, CredentialsConfig::default()).await;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if home.path().join("model-catalogs").is_dir()
                && std::fs::read_dir(home.path().join("model-catalogs"))
                    .unwrap()
                    .any(|entry| {
                        entry
                            .unwrap()
                            .path()
                            .extension()
                            .is_some_and(|ext| ext == "json")
                    })
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("startup should persist the catalog automatically");
    assert_eq!(catalog.lock().unwrap().2, 1);
}
