//! A new home starts with Main alone and a restart installs no teammates (ADR 0102).
//!
//! Failure modes this guards:
//! - startup seeds teammates into a new home or on restart;
//! - the first chat message to Main is not answered on a bare home.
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

async fn app(home: &Path) -> axum::Router {
    let mock = crate::support::signed::serve(
        axum::Router::new().merge(crate::support::responses_mock::routes(
            axum::routing::post(|axum::Json(_body): axum::Json<Value>| async {
                let chunk = json!({"choices":[{"index":0,"delta":{"content":"Queued."},"finish_reason":"stop"}]});
                format!("data: {chunk}\n\ndata: [DONE]\n\n")
            }),
        )),
    ).await;
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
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
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "offline-openai".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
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
    support::server::write_artifact(
        "core_chat_bootstrap.json",
        &json!({"mainReply":reply,"teammatesAfterRestart":teammates}),
    );
}
