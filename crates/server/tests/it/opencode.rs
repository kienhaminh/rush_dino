use std::path::Path;

use axum::{
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};

use crate::support::{self, signed::serve};

const KEY: &str = "sk-opencode-fixture-key";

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

fn profile(name: &str, auth: &str, model: &str, base_url: String) -> Value {
    json!({"name": name, "provider_kind": "opencode", "auth_method": auth, "default_model": model, "base_url": base_url, "api_key": KEY})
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

    for (auth, base_url) in [
        ("oauth", format!("{upstream}/inference")),
        ("none", format!("{upstream}/inference")),
        ("apikey", "ftp://opencode.ai/inference".to_owned()),
        ("apikey", format!("{upstream}/inference?plan=go")),
    ] {
        let response = create(&client, &base, profile("bad", auth, "glm-5.3", base_url)).await;
        assert!(!response.status().is_success(), "{auth} should be refused");
    }

    let zen: Value = create(
        &client,
        &base,
        profile("Zen", "apikey", "glm-5.3", format!("{upstream}/inference")),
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
        profile(
            "Go",
            "apikey",
            "glm-5.3",
            format!("{upstream}/inference/go/"),
        ),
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
        assert!(!chat(&client, &base, zen_id, model)
            .await
            .status()
            .is_success());
    }

    let bad_auth = client
        .put(format!("{base}/api/profiles/{zen_id}"))
        .json(&json!({"name": "Zen", "auth_method": "oauth", "default_model": "glm-5.3", "base_url": format!("{upstream}/inference")}))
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
