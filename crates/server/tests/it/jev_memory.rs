//! The TypeSafe (Jev) credential is stored and masked. Memory no longer reaches a turn from
//! files, so nothing here ranks memory files.
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::{json, Value};
use tower::util::ServiceExt;

use crate::support;

#[tokio::test]
async fn typesafe_credential_is_persisted_and_redacted() {
    let home = tempfile::tempdir().expect("temp home");
    let profile = ProviderProfile {
        id: "offline-openai".to_owned(),
        name: "Offline OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:9/v1".to_owned()),
    };
    let app = support::create_test_app(home.path(), vec![profile], "fixture-model").await;

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri("/api/credentials")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"typesafe_api_key": "test-secret"}).to_string(),
                ))
                .expect("credential request"),
        )
        .await
        .expect("credential response");
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("credential body");
    let masked: Value = serde_json::from_slice(&body).expect("masked credentials");
    assert_eq!(masked["typesafe_api_key"], "***");

    let stored =
        rushdino_common::CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .expect("stored credentials");
    assert_eq!(stored.typesafe_api_key.as_deref(), Some("test-secret"));
}
