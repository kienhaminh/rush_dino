use crate::support;

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{Method, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::util::ServiceExt;

async fn fake_chat_completion(State(fail): State<Arc<AtomicBool>>) -> Response {
    if fail.load(Ordering::SeqCst) {
        return (StatusCode::UNAUTHORIZED, "rejected").into_response();
    }
    (
        StatusCode::OK,
        [("content-type", "text/event-stream")],
        Body::from(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ),
    )
        .into_response()
}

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

/// Points Main chat at `fixture-model` on `profile_id`, as the server reads its config file.
fn pick(home: &std::path::Path, profile_id: &str) {
    let path = home.join("config.toml");
    let mut config = AppConfig::load_from_path(&path).expect("load config");
    config.chat_model_choice = Some(support::chat_on(profile_id, "fixture-model"));
    config.save_to_path(&path).expect("save config");
}

fn api_key_profile(id: &str, base_url: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(base_url.to_owned()),
    }
}

#[tokio::test]
async fn connection_checks_persist_per_profile_until_the_profile_changes() {
    let home = tempfile::tempdir().expect("create fixture home");
    let fail = Arc::new(AtomicBool::new(false));
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake provider");
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let fake = support::responses_mock::routes(post(fake_chat_completion)).with_state(fail.clone());
    let fake_task = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let mut secrets = HashMap::new();
    for id in ["first", "second"] {
        secrets.insert(
            id.to_owned(),
            ProfileSecrets {
                access_token: Some("fixture-api-key".to_owned()),
                ..ProfileSecrets::default()
            },
        );
    }
    let config = AppConfig {
        profiles: vec![
            api_key_profile("first", &base_url),
            api_key_profile("second", &base_url),
        ],
        chat_model_choice: Some(support::chat_on("first", "fixture-model")),
        ..AppConfig::default()
    };
    let credentials = CredentialsConfig {
        profiles: secrets,
        ..CredentialsConfig::default()
    };
    let (app, _state) = support::build_test_app_with_state(home.path(), config, credentials).await;

    let (status, unchecked) =
        send(&app, Method::GET, "/api/providers/first/connection", None).await;
    assert_eq!(status, StatusCode::OK, "{unchecked}");
    assert!(unchecked.is_null(), "an untested profile has no status");

    // A fresh OpenAI connection can test the harness model without a picker or CLI setup.
    let (_, unpicked) = send(
        &app,
        Method::POST,
        "/api/providers/second/test-connection",
        None,
    )
    .await;
    assert_eq!(unpicked["ok"], true, "{unpicked}");
    assert_eq!(unpicked["model"], "gpt-6.2-sol");
    let (_, second) = send(&app, Method::GET, "/api/providers/second/connection", None).await;
    assert_eq!(second["connected"], true, "{second}");

    let (_, tested) = send(
        &app,
        Method::POST,
        "/api/providers/first/test-connection",
        None,
    )
    .await;
    assert_eq!(tested["ok"], true, "{tested}");
    pick(home.path(), "second");
    fail.store(true, Ordering::SeqCst);
    let (_, failed) = send(
        &app,
        Method::POST,
        "/api/providers/second/test-connection",
        None,
    )
    .await;
    assert_eq!(failed["ok"], false, "{failed}");

    // A later request, as from another browser or origin, reads the same result.
    let (_, first) = send(&app, Method::GET, "/api/providers/first/connection", None).await;
    assert_eq!(first["connected"], true, "{first}");
    assert_eq!(first["model"], "fixture-model");
    assert!(first["checkedAt"].as_i64().unwrap() > 0);
    let (_, second) = send(&app, Method::GET, "/api/providers/second/connection", None).await;
    assert_eq!(second["connected"], false, "{second}");
    assert_eq!(
        second["message"],
        "Connection test failed. Check the profile credentials."
    );
    let stored = std::fs::read_to_string(home.path().join("provider-connections.json"))
        .expect("checks are stored in the data directory");
    assert!(!stored.contains("fixture-api-key"));
    assert!(!stored.contains(&base_url));

    // Editing the profile outside the server changes what was tested.
    let config_path = home.path().join("config.toml");
    let mut edited = AppConfig::load_from_path(&config_path).expect("load config");
    edited.profiles[1].base_url = Some(format!("{base_url}/edited"));
    edited.save_to_path(&config_path).expect("save config");
    let (_, second) = send(&app, Method::GET, "/api/providers/second/connection", None).await;
    assert!(second.is_null(), "{second}");

    // An OpenAI profile cannot be saved back to an API key.
    let (status, body) = send(
        &app,
        Method::PUT,
        "/api/profiles/first",
        Some(json!({
            "name": "first",
            "auth_method": "apikey",
            "base_url": base_url,
            "api_key": "fixture-api-key-new",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("Sign in from Settings"),
        "{body}"
    );
    let (_, first) = send(&app, Method::GET, "/api/providers/first/connection", None).await;
    assert!(!first.is_null(), "a refused save keeps the result");

    // Saving the profile through the API clears its result.
    let (status, _) = send(
        &app,
        Method::PUT,
        "/api/profiles/first",
        Some(json!({"name": "first", "auth_method": "oauth", "base_url": null})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, first) = send(&app, Method::GET, "/api/providers/first/connection", None).await;
    assert!(first.is_null(), "{first}");

    // Removing a profile drops its result.
    fail.store(false, Ordering::SeqCst);
    send(
        &app,
        Method::POST,
        "/api/providers/second/test-connection",
        None,
    )
    .await;
    let (status, _) = send(&app, Method::DELETE, "/api/profiles/second", None).await;
    assert_eq!(status, StatusCode::OK);
    let stored = std::fs::read_to_string(home.path().join("provider-connections.json"))
        .expect("read stored checks");
    assert!(!stored.contains("\"second\""), "{stored}");

    fake_task.abort();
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
    assert_eq!(config["chat_model_choice"]["model"], "gpt-6.2-sol");

    // Only the curated catalog can be chosen.
    for (model, expected) in [
        ("gpt-6.1-sol", StatusCode::BAD_REQUEST),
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
