use crate::support;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn send(app: &Router, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("origin", "http://localhost:28847");
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let response = app
        .clone()
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read response body");
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

// Failure cases: Settings saves an OpenAI or Anthropic API key, the refusal
// does not point at sign-in, the first sign-in connection is not Auto's, a later one replaces it.
#[tokio::test]
async fn fresh_settings_connection_signs_in_without_model_configuration() {
    let home = tempfile::tempdir().expect("create fixture home");
    let (app, state) = support::build_test_app_with_state(
        home.path(),
        AppConfig::default(),
        CredentialsConfig::default(),
    )
    .await;
    assert!(state.engine_opt().is_none());
    for (kind, auth, base_url) in [
        ("openai", "apikey", Value::Null),
        ("anthropic", "apikey", json!("https://proxy.example")),
    ] {
        let (status, body) = send(
            &app,
            Method::POST,
            "/api/profiles",
            Some(json!({
                "name": "Settings connection", "provider_kind": kind, "auth_method": auth,
                "base_url": base_url, "api_key": "fixture-api-key",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{kind} {auth}: {body}");
        assert!(
            body["error"]
                .as_str()
                .unwrap_or("")
                .contains("Sign in from Settings"),
            "{body}"
        );
    }
    let saved = std::fs::read_to_string(home.path().join("credentials.toml")).unwrap_or_default();
    assert!(!saved.contains("fixture-api-key"), "{saved}");

    let (status, profile) = send(
        &app,
        Method::POST,
        "/api/profiles",
        Some(json!({"name": "Settings connection", "provider_kind": "openai", "auth_method": "oauth"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{profile}");
    let id = profile["id"].as_str().unwrap();
    assert!(
        state.engine_opt().is_none(),
        "Main waits for the sign-in to finish"
    );
    // A second connection must not silently replace the one just configured.
    send(
        &app,
        Method::POST,
        "/api/profiles",
        Some(
            json!({"name": "Other connection", "provider_kind": "openai", "auth_method": "oauth"}),
        ),
    )
    .await;
    let (_, config) = send(&app, Method::GET, "/api/config", None).await;
    assert_eq!(config["chat_model_choice"]["profile_id"], id);
    assert_eq!(config["chat_model_choice"]["model"], "gpt-6.3-astra");

    // Only the curated catalog can be chosen.
    for (model, expected) in [
        ("gpt-5.6-sol", StatusCode::BAD_REQUEST),
        ("gpt-6.1-sol", StatusCode::BAD_REQUEST),
        ("gpt-5.6-luna", StatusCode::BAD_REQUEST),
        ("gpt-6.2-sol", StatusCode::OK),
        ("gpt-6.2-astra", StatusCode::OK),
    ] {
        let (status, body) = send(
            &app,
            Method::PATCH,
            "/api/config",
            Some(json!({"chat_model_choice": {"profile_id": id, "model": model}})),
        )
        .await;
        assert_eq!(status, expected, "{model}: {body}");
    }
    let (_, config) = send(&app, Method::GET, "/api/config", None).await;
    assert_eq!(config["chat_model_choice"]["model"], "gpt-6.2-astra");
}

// Failure cases: a sign-in profile saved or edited with a foreign, plain-http, userinfo,
// lookalike or port base URL; the official host refused.
#[tokio::test]
async fn sign_in_profiles_save_only_the_official_host() {
    let home = tempfile::tempdir().expect("create fixture home");
    let (app, _state) = support::build_test_app_with_state(
        home.path(),
        AppConfig::default(),
        CredentialsConfig::default(),
    )
    .await;
    for (kind, official, foreign) in [
        (
            "anthropic",
            "https://api.anthropic.com",
            [
                "https://claude.example.test",
                "http://api.anthropic.com",
                "https://user:pw@api.anthropic.com",
                "https://api.anthropic.com.evil",
                "https://api.anthropic.com:8443",
            ],
        ),
        (
            "openai",
            "https://chatgpt.com",
            [
                "https://openai.example.test",
                "http://chatgpt.com",
                "https://user@chatgpt.com",
                "https://chatgpt.com.evil",
                "https://api.openai.com:8443",
            ],
        ),
    ] {
        for url in foreign {
            let (status, body) = send(
                &app,
                Method::POST,
                "/api/profiles",
                Some(json!({"name": "Proxy", "provider_kind": kind, "auth_method": "oauth", "base_url": url})),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{kind} {url}: {body}");
            assert!(
                body["error"].as_str().unwrap_or("").contains("over HTTPS"),
                "{body}"
            );
        }
        let (status, profile) = send(
            &app,
            Method::POST,
            "/api/profiles",
            Some(json!({"name": format!("{kind} official"), "provider_kind": kind, "auth_method": "oauth", "base_url": official})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{kind}: {profile}");
        let id = profile["id"].as_str().expect("profile id").to_owned();
        let (status, body) = send(
            &app,
            Method::PUT,
            &format!("/api/profiles/{id}"),
            Some(json!({"name": format!("{kind} official"), "auth_method": "oauth", "base_url": foreign[0]})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{kind} edit: {body}");
        assert!(
            body["error"].as_str().unwrap_or("").contains("over HTTPS"),
            "{body}"
        );
    }
    let saved = std::fs::read_to_string(home.path().join("credentials.toml")).unwrap_or_default();
    assert!(
        !saved.contains("example.test") && !saved.contains(".evil"),
        "{saved}"
    );
}
