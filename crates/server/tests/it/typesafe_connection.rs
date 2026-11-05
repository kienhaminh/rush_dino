use crate::support;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::net::TcpListener;

async fn jev(
    State(fail): State<Arc<AtomicBool>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    assert_eq!(headers["authorization"], "Bearer fixture-typesafe-key");
    assert_eq!(body["model"], "jev-latest");
    assert_eq!(body["state"]["command"], "pwd");
    if fail.load(Ordering::SeqCst) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "fixture-typesafe-key private detail"})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({"answers": {"risky": {"type": "noul", "noul": 0.0}}})),
    )
}

#[tokio::test]
async fn typesafe_connection_tests_saved_key_and_invalidates_changed_credentials() {
    let fail = Arc::new(AtomicBool::new(false));
    let mock = support::signed::OwnedServer::start(
        Router::new()
            .route("/jev", post(jev))
            .with_state(fail.clone()),
    )
    .await;
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    AppConfig {
        host: "127.0.0.1".into(),
        port,
        data_dir: home.path().into(),
        db_path: home.path().join("data.db"),
        ..Default::default()
    }
    .save_to_path(&home.path().join("config.toml"))
    .unwrap();
    CredentialsConfig {
        api_secret: Some("typesafe-operator-secret".into()),
        typesafe_api_key: Some("fixture-typesafe-key".into()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let endpoint = format!("{}/jev", mock.base);
    let server = support::server::start_server_with_env(
        home.path(),
        port,
        "typesafe-operator-secret",
        &[("TYPESAFE_ENDPOINT", &endpoint), ("TYPESAFE_API_KEY", "")],
    )
    .await;
    let unauthenticated = reqwest::get(format!("{}/api/typesafe/connection", server.api.base))
        .await
        .unwrap();
    assert!(!unauthenticated.status().is_success());
    assert!(server.api.get("/api/typesafe/connection").await.is_null());
    let checked = server
        .api
        .post("/api/typesafe/test-connection", json!({}))
        .await;
    assert_eq!(checked["connected"], true, "{checked}");
    assert!(checked["checkedAt"].as_i64().unwrap() > 0);
    assert_eq!(server.api.get("/api/typesafe/connection").await, checked);
    let stored = std::fs::read_to_string(home.path().join("typesafe-connection.json")).unwrap();
    assert!(!stored.contains("fixture-typesafe-key"));
    fail.store(true, Ordering::SeqCst);
    let failed = server
        .api
        .post("/api/typesafe/test-connection", json!({}))
        .await;
    assert_eq!(failed["connected"], false, "{failed}");
    assert!(!failed.to_string().contains("fixture-typesafe-key"));
    assert!(!failed.to_string().contains("private detail"));
    assert_eq!(server.api.get("/api/typesafe/connection").await, failed);
    server
        .api
        .send(
            reqwest::Method::PATCH,
            "/api/credentials",
            json!({"typesafe_api_key": "changed-key"}),
        )
        .await;
    assert!(server.api.get("/api/typesafe/connection").await.is_null());
    assert!(!home.path().join("typesafe-connection.json").exists());
}
