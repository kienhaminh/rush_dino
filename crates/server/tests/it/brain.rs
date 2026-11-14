use crate::support;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn send(app: &axum::Router, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body");
    (
        status,
        serde_json::from_slice(&bytes).expect("json response"),
    )
}

#[tokio::test]
async fn brain_memory_management_e2e() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = support::signed::serve(axum::Router::new().merge(support::responses_mock::routes(
        axum::routing::post(|| async { "data: [DONE]\n\n" }),
    )))
    .await;
    let profile = ProviderProfile {
        id: "recorded".to_owned(),
        name: "Recorded OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let config_path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&config_path).expect("config");
    config.profiles = vec![profile];
    config.chat_model_choice = Some(support::chat_on("recorded", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "recorded".into(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;

    let (status, saved) = send(
        &app,
        Method::PATCH,
        "/api/system/soul-memory/file",
        json!({"filename": "MEMORY.md", "content": "# Preferences\nConcise answers\n"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["content"], "# Preferences\nConcise answers\n");
    let (status, refused) = send(
        &app,
        Method::PATCH,
        "/api/system/soul-memory/file",
        json!({"filename": "IDENTITY.md", "content": "x".repeat(2_001)}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        refused.to_string().contains("the limit is 2000"),
        "{refused}"
    );

    let note_path = "/api/system/soul-memory/daily/2024-02-29";
    let (status, note) = send(
        &app,
        Method::PUT,
        note_path,
        json!({"content": "First note"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(note["name"], "memory/daily/2024-02-29.md");
    let (status, note) = send(
        &app,
        Method::PUT,
        note_path,
        json!({"content": "Updated note"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(note["content"], "Updated note");
    let (status, _) = send(
        &app,
        Method::PUT,
        "/api/system/soul-memory/daily/2024-02-30",
        json!({"content": "Invalid"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, state) = send(&app, Method::GET, "/api/system/soul-memory", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state["memory"]["content"],
        "# Preferences\nConcise answers\n"
    );
    assert!(state["dailyFiles"]
        .as_array()
        .expect("daily files")
        .iter()
        .any(|file| file["content"] == "Updated note"));
}
