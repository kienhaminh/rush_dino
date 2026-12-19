use crate::support;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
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

fn oauth_profile(id: &str, provider_kind: Provider) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind,
        auth_method: AuthMethod::OAuth,
        base_url: None,
    }
}

async fn app() -> (tempfile::TempDir, Router, rushdino_server::AppState) {
    let home = tempfile::tempdir().expect("create fixture home");
    let config = AppConfig {
        profiles: vec![
            oauth_profile("codex", Provider::OpenAI),
            oauth_profile("claude", Provider::Anthropic),
        ],
        ..AppConfig::default()
    };
    let (app, state) =
        support::build_test_app_with_state(home.path(), config, CredentialsConfig::default()).await;
    (home, app, state)
}

#[tokio::test]
async fn openai_sign_in_listens_for_its_redirect_and_rejects_unknown_state() {
    let (_home, app, state) = app().await;
    let port = support::free_port();
    state.set_oauth_callback_port_for_tests(port);

    let (status, started) = send(
        &app,
        Method::POST,
        "/api/providers/codex/connect-oauth/start",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["callback_listening"], true);
    let session_id = started["session_id"].as_str().unwrap().to_owned();
    let status_uri = format!("/api/providers/codex/connect-oauth/status?session_id={session_id}");
    let (_, waiting) = send(&app, Method::GET, &status_uri, None).await;
    assert_eq!(waiting, json!({ "status": "waiting" }));

    // A second sign-in shares the running listener.
    let (_, again) = send(
        &app,
        Method::POST,
        "/api/providers/codex/connect-oauth/start",
        None,
    )
    .await;
    assert_eq!(again["callback_listening"], true);

    let client = reqwest::Client::new();
    let response = client
        .get(format!(
            "http://127.0.0.1:{port}/auth/callback?code=fixture-code&state=unknown-state"
        ))
        .send()
        .await
        .expect("the callback listens on localhost");
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
    let page = response.text().await.unwrap();
    assert!(page.contains("expired"), "{page}");
    assert!(!page.contains("fixture-code"));
    let (_, still_waiting) = send(&app, Method::GET, &status_uri, None).await;
    assert_eq!(still_waiting["status"], "waiting");

    // A pasted redirect without a code fails, and the web can read why.
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/providers/codex/connect-oauth/complete",
        Some(json!({ "session_id": session_id, "redirect_url": "http://localhost:1455/auth/callback" })),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
    let (_, failed) = send(&app, Method::GET, &status_uri, None).await;
    assert_eq!(failed["status"], "failed", "{failed}");

    let (_, other) = send(
        &app,
        Method::GET,
        "/api/providers/codex/connect-oauth/status?session_id=missing",
        None,
    )
    .await;
    assert_eq!(other["status"], "expired");
}

#[tokio::test]
async fn sign_in_falls_back_to_pasting_when_the_port_is_taken_or_unused() {
    let (_home, app, state) = app().await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("hold a port");
    state.set_oauth_callback_port_for_tests(taken.local_addr().unwrap().port());

    let (status, started) = send(
        &app,
        Method::POST,
        "/api/providers/codex/connect-oauth/start",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["callback_listening"], false);

    // Claude shows its code on its own page, so nothing listens for it.
    let (status, claude) = send(
        &app,
        Method::POST,
        "/api/providers/claude/connect-oauth/start",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{claude}");
    assert_eq!(claude["callback_listening"], false);
}

#[tokio::test]
async fn two_desktops_share_one_server_subscription_profile() {
    let home = tempfile::tempdir().unwrap();
    let (app, state) = support::build_test_app_with_state(
        home.path(),
        AppConfig::default(),
        CredentialsConfig::default(),
    )
    .await;
    let path = "/api/providers/subscriptions/openai/profile";
    let ((a, first), (b, second)) = tokio::join!(
        send(&app, Method::POST, path, Some(json!({}))),
        send(&app, Method::POST, path, Some(json!({})))
    );
    assert_eq!((a, b), (StatusCode::OK, StatusCode::OK));
    assert!(first["id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(first, second);
    let (status, claude) = send(
        &app,
        Method::POST,
        "/api/providers/subscriptions/anthropic/profile",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(first, claude);
    assert_eq!(
        state.config_store().load_config().unwrap().profiles.len(),
        2
    );
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/providers/subscriptions/other/profile",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn extra_subscription_stays_pending_until_exchange_and_is_bound_to_its_own_id() {
    let (_home, app, state) = app().await;
    let path = "/api/providers/subscriptions/anthropic/accounts/start";
    for invalid in ["  ".to_owned(), "CLAUDE".to_owned(), "x".repeat(65)] {
        let (status, _) = send(&app, Method::POST, path, Some(json!({"name":invalid}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let mut ids = Vec::new();
    for name in ["Work", "Personal"] {
        let (status, started) = send(&app, Method::POST, path, Some(json!({"name":name}))).await;
        assert_eq!(status, StatusCode::OK);
        let id = started["profile_id"].as_str().unwrap();
        assert!(uuid::Uuid::parse_str(id).is_ok());
        assert!(!ids.contains(&id.to_owned()));
        ids.push(id.to_owned());
        let session = started["session_id"].as_str().unwrap();
        let status_url = format!("/api/providers/{id}/connect-oauth/status?session_id={session}");
        let (_, pending) = send(&app, Method::GET, &status_url, None).await;
        assert_eq!(pending["status"], "waiting");
        let body = json!({"session_id":session, "redirect_url":""});
        let (wrong, _) = send(
            &app,
            Method::POST,
            "/api/providers/claude/connect-oauth/complete",
            Some(body.clone()),
        )
        .await;
        assert_eq!(wrong, StatusCode::BAD_REQUEST);
        let (failed, _) = send(
            &app,
            Method::POST,
            &format!("/api/providers/{id}/connect-oauth/complete"),
            Some(body),
        )
        .await;
        assert_eq!(failed, StatusCode::BAD_GATEWAY);
        let (_, outcome) = send(&app, Method::GET, &status_url, None).await;
        assert_eq!(outcome["status"], "failed");
    }
    assert_eq!(
        state.config_store().load_config().unwrap().profiles.len(),
        2
    );
    let credentials = state.config_store().load_credentials().unwrap();
    assert!(ids.iter().all(|id| !credentials.profiles.contains_key(id)));
}
