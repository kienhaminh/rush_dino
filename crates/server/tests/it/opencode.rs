use std::path::Path;

use axum::{
    Json, Router,
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::post,
};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::{Value, json};

use crate::support::{self, signed::serve};

const KEY: &str = "sk-opencode-fixture-key";

async fn main_completions(Json(body): Json<Value>) -> String {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("main:{}", body["model"])}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn completions(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    assert_eq!(headers["authorization"], format!("Bearer {KEY}"));
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("completions:{}", body["model"].as_str().unwrap())}, "finish_reason": "stop"}]});
    (
        [("content-type", "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
        .into_response()
}

async fn messages(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    assert_eq!(headers["x-api-key"], KEY);
    let model = body["model"].as_str().unwrap();
    if body["stream"] != json!(true) {
        return Json(json!({"id": "msg_1", "type": "message", "role": "assistant", "model": model, "content": [{"type": "text", "text": format!("messages:{model}")}], "stop_reason": "end_turn", "usage": {"input_tokens": 3, "output_tokens": 2}})).into_response();
    }
    let events = [
        json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "model": model, "content": [], "usage": {"input_tokens": 3, "output_tokens": 0}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": format!("messages:{model}")}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 2}}),
        json!({"type": "message_stop"}),
    ];
    let body: String = events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect();
    ([("content-type", "text/event-stream")], body).into_response()
}

async fn create(client: &reqwest::Client, base: &str, payload: Value) -> reqwest::Response {
    client
        .post(format!("{base}/api/profiles"))
        .json(&payload)
        .send()
        .await
        .unwrap()
}

fn profile(name: &str, auth: &str, base_url: String) -> Value {
    json!({"name": name, "provider_kind": "opencode", "auth_method": auth, "base_url": base_url, "api_key": KEY})
}

async fn build_app_with_main(home: &Path, mut config: AppConfig) -> Router {
    let main_upstream = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            main_completions,
        ))),
    )
    .await;
    config.profiles.push(ProviderProfile {
        id: "main-openai".into(),
        name: "Main OpenAI".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{main_upstream}/v1")),
    });
    config.chat_model_choice = Some(support::chat_on("main-openai", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "main-openai".into(),
        ProfileSecrets {
            access_token: Some("main-openai-test-key".into()),
            ..Default::default()
        },
    );
    support::build_test_app(home, config, credentials).await
}

async fn model_ids(client: &reqwest::Client, base: &str, id: &str) -> Vec<String> {
    let models: Value = client
        .get(format!("{base}/api/providers/{id}/models"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    models
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn chat(client: &reqwest::Client, base: &str, id: &str, model: &str) -> reqwest::Response {
    client
        .post(format!("{base}/api/chat"))
        .json(&json!({"profile_id": id, "model": model, "message": "Reply with the model name"}))
        .send()
        .await
        .unwrap()
}

// Failure cases: non-key auth or unsafe base URLs admitted, Go and Zen sharing one catalog,
// a model reaching the wrong wire API, Gemini or unknown models accepted, the key on disk
// outside credentials.toml.
#[tokio::test]
async fn zen_and_go_profiles_route_each_model_to_its_wire_api() {
    let home = tempfile::tempdir().unwrap();
    let upstream = serve(
        Router::new()
            .route("/inference/openai/v1/chat/completions", post(completions))
            .route("/inference/go/anthropic/v1/messages", post(messages)),
    )
    .await;
    let base = serve(build_app_with_main(home.path(), AppConfig::default()).await).await;
    let client = reqwest::Client::new();

    for (auth, base_url) in [
        ("oauth", format!("{upstream}/inference")),
        ("none", format!("{upstream}/inference")),
        ("apikey", "ftp://opencode.ai/inference".to_owned()),
        ("apikey", format!("{upstream}/inference?plan=go")),
    ] {
        let response = create(&client, &base, profile("bad", auth, base_url)).await;
        assert!(!response.status().is_success(), "{auth} should be refused");
    }

    let zen: Value = create(
        &client,
        &base,
        profile("Zen", "apikey", format!("{upstream}/inference")),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let go: Value = create(
        &client,
        &base,
        profile("Go", "apikey", format!("{upstream}/inference/go/")),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let (zen_id, go_id) = (zen["id"].as_str().unwrap(), go["id"].as_str().unwrap());

    let zen_models = model_ids(&client, &base, zen_id).await;
    let go_models = model_ids(&client, &base, go_id).await;
    assert!(zen_models.iter().any(|id| id == "claude-sonnet-5-5"));
    assert!(!go_models.iter().any(|id| id == "claude-sonnet-5-5"));
    assert!(go_models.iter().any(|id| id == "minimax-m3"));
    for models in [&zen_models, &go_models] {
        assert!(!models.iter().any(|id| id.starts_with("gemini")));
    }

    let zen_reply: Value = chat(&client, &base, zen_id, "glm-5.3")
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(zen_reply["content"], "completions:glm-5.3");
    let go_response = chat(&client, &base, go_id, "minimax-m3").await;
    assert!(
        go_response.status().is_success(),
        "{}",
        go_response.text().await.unwrap()
    );
    let go_reply: Value = go_response.json().await.unwrap();
    assert_eq!(go_reply["content"], "messages:minimax-m3");
    for model in ["gemini-3.1-pro", "no-such-model"] {
        assert!(
            !chat(&client, &base, zen_id, model)
                .await
                .status()
                .is_success()
        );
    }

    let bad_auth = client
        .put(format!("{base}/api/profiles/{zen_id}"))
        .json(&json!({"name": "Zen", "auth_method": "oauth", "base_url": format!("{upstream}/inference")}))
        .send()
        .await
        .unwrap();
    assert!(!bad_auth.status().is_success());

    let config = std::fs::read_to_string(home.path().join("config.toml")).unwrap();
    assert!(!config.contains(KEY));
    assert!(
        std::fs::read_to_string(home.path().join("credentials.toml"))
            .unwrap()
            .contains(KEY)
    );

    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("opencode-routing.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(
        artifact,
        serde_json::to_vec_pretty(&json!({"zenModels": zen_models.len(), "goModels": go_models.len(), "zenReply": zen_reply["content"], "goReply": go_reply["content"]})).unwrap(),
    )
    .unwrap();
}

type Upstream = std::sync::Arc<std::sync::Mutex<UpstreamState>>;

struct UpstreamState {
    live: axum::http::StatusCode,
    metadata: axum::http::StatusCode,
    live_requests: usize,
    added: Vec<&'static str>,
}

async fn live_models(axum::extract::State(state): axum::extract::State<Upstream>) -> Response {
    let mut state = state.lock().unwrap();
    state.live_requests += 1;
    let fixed = [
        "glm-5.3",
        "brand-new-free",
        "gemini-3.1-pro",
        "unknown-to-everyone",
    ];
    let ids: Vec<&str> = fixed
        .iter()
        .copied()
        .chain(state.added.iter().copied())
        .collect();
    let body = json!({"object": "list", "data": ids.iter().map(|id| json!({"id": id, "object": "model"})).collect::<Vec<_>>()});
    (state.live, Json(body)).into_response()
}

async fn metadata(axum::extract::State(state): axum::extract::State<Upstream>) -> Response {
    let body = json!({"opencode": {"npm": "@ai-sdk/openai-compatible", "models": {
        "glm-5.3": {"name": "GLM 5.3", "cost": {"input": 1.4, "output": 4.4}, "limit": {"context": 204800}, "reasoning": true},
        "late-arrival": {"name": "Late Arrival", "provider": {"npm": "@ai-sdk/openai"}, "cost": {"input": 1, "output": 2}},
        "brand-new-free": {"name": "Brand New Free", "provider": {"npm": "@ai-sdk/anthropic"}, "cost": {"input": 0, "output": 0}},
        "gemini-3.1-pro": {"name": "Gemini 3.1 Pro", "provider": {"npm": "@ai-sdk/google"}, "cost": {"input": 2, "output": 12}}
    }}});
    (state.lock().unwrap().metadata, Json(body)).into_response()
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

// Failure cases: a live-only model unusable or routed by name instead of metadata, free models
// unmarked, Gemini or unroutable ids listed, an outage losing the last good list, a metadata
// outage dropping models the bundled snapshot can still route, the cache lost on restart.
#[tokio::test]
async fn live_catalog_lists_routes_and_marks_free_models() {
    let home = tempfile::tempdir().unwrap();
    let state: Upstream = std::sync::Arc::new(std::sync::Mutex::new(UpstreamState {
        live: axum::http::StatusCode::OK,
        metadata: axum::http::StatusCode::OK,
        live_requests: 0,
        added: Vec::new(),
    }));
    let upstream = serve(
        Router::new()
            .route("/inference/v1/models", axum::routing::get(live_models))
            .route("/api.json", axum::routing::get(metadata))
            .route("/inference/openai/v1/chat/completions", post(completions))
            .route("/inference/anthropic/v1/messages", post(messages))
            .with_state(state.clone()),
    )
    .await;
    let config = AppConfig {
        opencode_metadata_url: format!("{upstream}/api.json"),
        ..AppConfig::default()
    };
    let base = serve(build_app_with_main(home.path(), config).await).await;
    let client = reqwest::Client::new();
    let zen: Value = create(
        &client,
        &base,
        profile("Zen", "apikey", format!("{upstream}/inference")),
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let id = zen["id"].as_str().unwrap();
    let verify_url = format!("{base}/api/providers/{id}/verify");
    let models_url = format!("{base}/api/providers/{id}/models");

    client
        .get(&verify_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (source, live) = listed(&client, &models_url).await;
    assert_eq!(source, "opencode_api");
    let ids: Vec<&str> = live.iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["glm-5.3", "brand-new-free"]);
    assert_eq!(live[0]["is_free"], false);
    assert_eq!(live[0]["context_window"], 204800);
    assert_eq!(live[1]["is_free"], true);
    assert_eq!(live[1]["name"], "Brand New Free");

    support::pick_chat_model(&client, &base, id, "brand-new-free").await;
    let reply = chat(&client, &base, id, "brand-new-free").await;
    assert!(
        reply.status().is_success(),
        "{}",
        reply.text().await.unwrap()
    );
    let reply: Value = reply.json().await.unwrap();
    assert_eq!(reply["content"], "messages:brand-new-free");

    state.lock().unwrap().live = axum::http::StatusCode::SERVICE_UNAVAILABLE;
    client
        .get(&verify_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (source, kept) = listed(&client, &models_url).await;
    assert_eq!(source, "cached_catalog");
    assert_eq!(kept, live);

    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let credentials =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    let restarted = serve(support::build_test_app(home.path(), config, credentials).await).await;
    let (_, after_restart) =
        listed(&client, &format!("{restarted}/api/providers/{id}/models")).await;
    assert_eq!(after_restart, live);

    {
        let mut state = state.lock().unwrap();
        state.live = axum::http::StatusCode::OK;
        state.metadata = axum::http::StatusCode::SERVICE_UNAVAILABLE;
    }
    client
        .get(&verify_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (_, without_metadata) = listed(&client, &models_url).await;
    let ids: Vec<&str> = without_metadata
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["glm-5.3", "brand-new-free"]);
    assert_eq!(without_metadata[1]["is_free"], true);

    for entry in std::fs::read_dir(home.path().join("model-catalogs")).unwrap() {
        let bytes = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        assert!(!bytes.contains(KEY));
    }
    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("opencode-live-catalog.json");
    std::fs::write(
        artifact,
        serde_json::to_vec_pretty(&json!({"live": live, "afterOutage": kept, "withoutMetadata": without_metadata, "liveRequests": state.lock().unwrap().live_requests})).unwrap(),
    )
    .unwrap();
}

fn cached_ids(home: &Path) -> Option<Vec<String>> {
    let entry = std::fs::read_dir(home.join("model-catalogs"))
        .ok()?
        .next()?
        .ok()?;
    let snapshot: Value = serde_json::from_slice(&std::fs::read(entry.path()).ok()?).ok()?;
    Some(
        snapshot["models"]
            .as_array()?
            .iter()
            .map(|model| model["id"].as_str().unwrap().to_owned())
            .collect(),
    )
}

async fn wait_for_ids(home: &Path, expected: &[&str]) {
    for _ in 0..100 {
        if cached_ids(home).is_some_and(|ids| ids == expected) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("catalog never became {expected:?}: {:?}", cached_ids(home));
}

// Failure case: a server left running keeps a stale list (and stale routes) until someone opens
// a picker or verifies the profile.
#[tokio::test]
async fn background_sync_refreshes_a_stale_catalog_without_a_request() {
    let home = tempfile::tempdir().unwrap();
    let state: Upstream = std::sync::Arc::new(std::sync::Mutex::new(UpstreamState {
        live: axum::http::StatusCode::OK,
        metadata: axum::http::StatusCode::OK,
        live_requests: 0,
        added: Vec::new(),
    }));
    let upstream = serve(
        Router::new()
            .route("/inference/v1/models", axum::routing::get(live_models))
            .route("/api.json", axum::routing::get(metadata))
            .with_state(state.clone()),
    )
    .await;
    let config = AppConfig {
        opencode_metadata_url: format!("{upstream}/api.json"),
        ..AppConfig::default()
    };
    let base =
        serve(support::build_test_app(home.path(), config, CredentialsConfig::default()).await)
            .await;
    let client = reqwest::Client::new();
    create(
        &client,
        &base,
        profile("Zen", "apikey", format!("{upstream}/inference")),
    )
    .await
    .error_for_status()
    .unwrap();
    wait_for_ids(home.path(), &["glm-5.3", "brand-new-free"]).await;

    let path = std::fs::read_dir(home.path().join("model-catalogs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut snapshot: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    snapshot["synced_at"] = json!(0);
    std::fs::write(&path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let requests_before = {
        let mut state = state.lock().unwrap();
        state.added.push("late-arrival");
        state.live_requests
    };

    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let credentials =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    let _restarted = support::build_test_app(home.path(), config, credentials).await;
    wait_for_ids(home.path(), &["glm-5.3", "brand-new-free", "late-arrival"]).await;
    assert_eq!(state.lock().unwrap().live_requests, requests_before + 1);
}
