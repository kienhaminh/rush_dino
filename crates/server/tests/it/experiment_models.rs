//! Experiments and the models they compare over the HTTP API, with an offline Ollama profile:
//! - an omitted model resolves to Main's default and repeated models are kept once;
//! - an Experiment without models, an unknown profile or an unlisted catalog model is refused
//!   with stable codes;
//! - the model list can be replaced until the Experiment is archived;
//! - the removed Variant, verdict, judge and promotion routes are gone.
//!
//! Writes the responses to `$CARGO_TARGET_TMPDIR/experiment_models.json`.
//!
//! Failure modes this guards:
//! - a duplicate model queues its Trials twice;
//! - models on catalog-less profiles are always rejected;
//! - an archived Experiment still takes a new model list.
use crate::support;

use std::path::Path;

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
    routing::post,
};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

async fn main_reply(Json(body): Json<Value>) -> String {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("main:{}", body["model"])}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn send(app: &axum::Router, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let payload = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read body");
    (
        status,
        serde_json::from_slice(&payload).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn experiments_list_distinct_resolved_models_until_archived() {
    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("default config");
    let main_upstream = crate::support::signed::serve(
        Router::new().merge(crate::support::responses_mock::routes(post(main_reply))),
    )
    .await;
    config.profiles = vec![
        ProviderProfile {
            id: "main-openai".to_owned(),
            name: "Main OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{main_upstream}/v1")),
        },
        ProviderProfile {
            id: "offline-ollama".to_owned(),
            name: "Offline Ollama".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            base_url: Some("http://127.0.0.1:11434".to_owned()),
        },
        ProviderProfile {
            // OpenAI's own endpoint runs only the models its catalog lists.
            id: "openai-catalog".to_owned(),
            name: "OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: None,
        },
    ];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "main-openai".to_owned(),
        model: "gpt-6.1-terra".to_owned(),
    });
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "main-openai".to_owned(),
        ProfileSecrets {
            api_key: Some("main-openai-test-key".to_owned()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let mut artifact = serde_json::Map::new();

    let (status, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({
            "name": "Three models",
            "description": "Which model handles the release notes?",
            "models": [
                {},
                {"profileId": "offline-ollama", "model": "llama3.2"},
                {"profileId": "offline-ollama", "model": "qwen3"},
                {"profileId": "offline-ollama", "model": "llama3.2"},
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{experiment}");
    assert_eq!(
        experiment["models"],
        json!([
            {"profileId": "main-openai", "model": "gpt-6.1-terra"},
            {"profileId": "offline-ollama", "model": "llama3.2"},
            {"profileId": "offline-ollama", "model": "qwen3"},
        ])
    );
    let exp_id = experiment["id"].as_str().expect("experiment id").to_owned();
    artifact.insert("created".into(), experiment);

    for (body, status_code, code) in [
        (
            json!({"name": "None", "models": []}),
            StatusCode::BAD_REQUEST,
            None,
        ),
        (
            json!({"name": "  ", "models": [{}]}),
            StatusCode::BAD_REQUEST,
            None,
        ),
        (
            json!({"name": "Bad", "models": [{"profileId": "openai-catalog", "model": "no-such-model"}]}),
            StatusCode::BAD_REQUEST,
            Some("experiment_unknown_reference"),
        ),
        (
            json!({"name": "Bad", "models": [{"profileId": "no-such-profile"}]}),
            StatusCode::BAD_REQUEST,
            Some("experiment_unknown_reference"),
        ),
        (
            json!({"name": "Bad", "models": [{"prompt": {"agentPrompt": "x"}}]}),
            StatusCode::UNPROCESSABLE_ENTITY,
            None,
        ),
    ] {
        let (status, error) = send(&app, Method::POST, "/api/experiments", body.clone()).await;
        assert_eq!(status, status_code, "{body}: {error}");
        if let Some(code) = code {
            assert_eq!(error["code"], code, "{body}: {error}");
        }
        artifact.insert(format!("refused {body}"), error);
    }

    let models = format!("/api/experiments/{exp_id}/models");
    let (status, replaced) = send(
        &app,
        Method::PUT,
        &models,
        json!({"models": [{"profileId": "offline-ollama", "model": "qwen3"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    assert_eq!(
        replaced["models"],
        json!([{"profileId": "offline-ollama", "model": "qwen3"}])
    );
    let (status, view) = send(
        &app,
        Method::GET,
        &format!("/api/experiments/{exp_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["models"], replaced["models"]);
    assert!(view.get("variants").is_none(), "{view}");
    artifact.insert("experiment".into(), view);

    for (method, uri) in [
        (Method::POST, format!("/api/experiments/{exp_id}/variants")),
        (Method::GET, "/api/promotions".to_owned()),
        (
            Method::PUT,
            format!("/api/experiments/{exp_id}/inputs/inp_x/verdict"),
        ),
        (
            Method::POST,
            format!("/api/experiments/{exp_id}/inputs/inp_x/judgements"),
        ),
    ] {
        let (status, _) = send(&app, method.clone(), &uri, json!({})).await;
        assert!(
            matches!(
                status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{method} {uri}: {status}"
        );
    }

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp_id}/archive"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, closed) = send(&app, Method::PUT, &models, json!({"models": [{}]})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{closed}");
    assert_eq!(closed["code"], "experiment_archived");
    let (status, list) = send(&app, Method::GET, "/api/experiments", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list["items"][0]["archivedAt"].is_string());

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("experiment_models.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&Value::Object(artifact)).expect("artifact json"),
    )
    .expect("write artifact");
}
