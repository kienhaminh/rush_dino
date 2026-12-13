//! A new home starts with Main alone and a restart installs no teammates (ADR 0102).
//!
//! Failure modes this guards:
//! - startup seeds teammates into a new home or on restart;
//! - the first chat message to Main is not answered on a bare home;
//! - a provider `rushdino configure` saves while the server runs needs a restart to work.
use crate::support;

use std::path::Path;

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

/// An offline OpenAI-compatible endpoint whose every answer is "Queued.".
async fn mock_provider() -> String {
    crate::support::signed::serve(
        axum::Router::new().merge(crate::support::responses_mock::routes(
            axum::routing::post(|axum::Json(_body): axum::Json<Value>| async {
                let chunk = json!({"choices":[{"index":0,"delta":{"content":"Queued."},"finish_reason":"stop"}]});
                format!("data: {chunk}\n\ndata: [DONE]\n\n")
            }),
        )),
    ).await
}

/// Connects Main chat to the offline endpoint at `mock`.
fn add_mock_profile(config: &mut AppConfig, credentials: &mut CredentialsConfig, mock: &str) {
    config.profiles = vec![ProviderProfile {
        id: "offline-openai".to_owned(),
        name: "OpenAI test mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "offline-openai".to_owned(),
        model: "gpt-6.1-terra".to_owned(),
    });
    credentials.profiles.insert(
        "offline-openai".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
}

async fn app(home: &Path) -> axum::Router {
    let mock = mock_provider().await;
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    let mut credentials = CredentialsConfig::default();
    add_mock_profile(&mut config, &mut credentials, &mock);
    build(home, config, credentials).await
}

async fn build(home: &Path, config: AppConfig, credentials: CredentialsConfig) -> axum::Router {
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    config.save_to_path(&config_path).unwrap();
    credentials.save_to_path(&credentials_path).unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.join("data.db"))
        .await
        .unwrap();
    let (app, state) = rushdino_server::build_app_with_state(
        std::sync::Arc::new(config),
        std::sync::Arc::new(credentials),
        config_path,
        credentials_path,
        std::sync::Arc::new(pool),
    )
    .await
    .unwrap();
    support::signed::sign_as_operator(app, state.hmac_secret_for_tests().to_vec())
}

async fn request(app: &axum::Router, method: &str, uri: &str) -> (StatusCode, Vec<u8>) {
    send(app, method, uri, None).await
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read body");
    (status, bytes.to_vec())
}

async fn team(app: &axum::Router) -> Vec<Value> {
    let (status, body) = request(app, "GET", "/api/agents").await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice::<Value>(&body).expect("json")["items"]
        .as_array()
        .expect("items")
        .clone()
}

#[tokio::test]
async fn a_new_home_starts_with_main_alone() {
    let home = tempfile::tempdir().expect("home");
    init::ensure_rushdino_dir_at(home.path()).expect("first start");
    let app = app(home.path()).await;
    assert_eq!(
        team(&app).await,
        Vec::<Value>::new(),
        "startup must not seed teammates"
    );

    // A fresh home shows a default English welcome message before any LLM call.
    let (status, body) = request(&app, "GET", "/api/conversations/desktop").await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let before_chat: Value = serde_json::from_slice(&body).unwrap();
    let initial_messages = before_chat["messages"].as_array().expect("messages");
    assert_eq!(initial_messages.len(), 1, "{before_chat}");
    assert_eq!(initial_messages[0]["role"], "assistant");
    assert_eq!(
        initial_messages[0]["content"],
        rushdino_agent::fresh_bootstrap::DEFAULT_WELCOME_MESSAGE
    );

    let (status, body) = send(&app, "POST", "/api/chat", Some(json!({"message":"Hello"}))).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let reply: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(reply["conversation_id"], "desktop");
    assert_eq!(reply["status"], "completed");
    assert_eq!(reply["content"], "Queued.");

    init::ensure_rushdino_dir_at(home.path()).expect("next start");
    let restarted = self::app(home.path()).await;
    let teammates = team(&restarted).await;
    assert!(
        teammates.is_empty(),
        "restart installed teammates: {teammates:?}"
    );
    assert_eq!(
        std::fs::read_dir(home.path().join("agents"))
            .unwrap()
            .count(),
        0
    );
    let (status, body) = request(&restarted, "GET", "/api/conversations/desktop").await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let after_restart: Value = serde_json::from_slice(&body).unwrap();
    let welcome_count = after_restart["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["content"] == rushdino_agent::fresh_bootstrap::DEFAULT_WELCOME_MESSAGE)
        .count();
    assert_eq!(
        welcome_count, 1,
        "restart must not duplicate the welcome message"
    );
    support::server::write_artifact(
        "core_chat_bootstrap.json",
        &json!({"mainReply":reply,"teammatesAfterRestart":teammates}),
    );
}

/// `rushdino configure` writes a provider into the files of a server that is already running;
/// `POST /api/config/reload` lets Main answer on it without a restart.
#[tokio::test]
async fn a_provider_saved_on_disk_while_running_works_after_a_reload() {
    let home = tempfile::tempdir().expect("home");
    init::ensure_rushdino_dir_at(home.path()).expect("first start");
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    // No coding CLI from this machine may stand in for the provider.
    config.local_clis.discover_system_paths = false;
    let app = build(home.path(), config, CredentialsConfig::default()).await;

    let (status, body) = send(&app, "POST", "/api/chat", Some(json!({"message":"Hello"}))).await;
    assert_ne!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let (_, body) = request(&app, "GET", "/healthz").await;
    let health: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(health["chat_ready"], false);

    // What the CLI does: edit the files on disk, leaving the server alone.
    let mock = mock_provider().await;
    let config_path = home.path().join("config.toml");
    let credentials_path = home.path().join("credentials.toml");
    let mut config = AppConfig::load_from_path(&config_path).unwrap();
    let mut credentials = CredentialsConfig::load_from_path(&credentials_path).unwrap();
    add_mock_profile(&mut config, &mut credentials, &mock);
    config.save_to_path(&config_path).unwrap();
    credentials.save_to_path(&credentials_path).unwrap();

    let (status, body) = send(&app, "POST", "/api/config/reload", None).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let reply: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(reply["chatReady"], true, "{reply}");

    let (status, body) = send(&app, "POST", "/api/chat", Some(json!({"message":"Hello"}))).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let reply: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(reply["content"], "Queued.");
}
