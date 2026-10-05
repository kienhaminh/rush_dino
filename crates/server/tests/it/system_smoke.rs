use crate::support;

use std::path::Path;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use tower::util::ServiceExt;

async fn create_test_app(home: &Path) -> axum::Router {
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "llama3.2".to_owned(),
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    };
    support::create_test_app(home, vec![profile]).await
}

async fn create_operator_test_app(home: &Path) -> axum::Router {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "llama3.2".to_owned(),
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    };
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        profile.id.clone(),
        profile.default_model.clone(),
    ));
    config.profiles = vec![profile];
    config.security.hmac_auth_enabled = true;
    support::build_test_app(
        home,
        config,
        CredentialsConfig {
            api_secret: Some("system-smoke-operator-secret".to_owned()),
            ..Default::default()
        },
    )
    .await
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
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
        .expect("read response body");
    (
        status,
        serde_json::from_slice(&payload).expect("response should be json"),
    )
}

async fn send_empty(app: &axum::Router, method: Method, uri: &str) -> (StatusCode, Value) {
    send_json(app, method, uri, json!({})).await
}

async fn send_operator_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Vec<u8>) {
    const SECRET: &str = "system-smoke-operator-secret";
    let body = if body.is_null() {
        Vec::new()
    } else {
        serde_json::to_vec(&body).expect("serialize operator request")
    };
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock is after epoch")
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(timestamp, &nonce, method.as_str(), uri, &body),
    );
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .header(
                    "authorization",
                    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}"),
                )
                .body(Body::from(body))
                .expect("build operator request"),
        )
        .await
        .expect("send operator request");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read operator response")
        .to_vec();
    (status, bytes)
}

#[tokio::test]
async fn startup_reconciles_stale_runs_and_provider_reload_preserves_history() {
    let home = tempfile::tempdir().expect("create temp home");
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("init pool");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("migrate");
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, title, provider, model, created_at, updated_at)
         VALUES ('stale-run', 'assistant', 'running', 'Interrupted run', 'ollama', 'llama3.2', ?1, ?1)",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&pool)
    .await
    .expect("seed stale run");
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, title, provider, model, created_at, updated_at)
         VALUES ('post-boot-run', 'assistant', 'running', 'Started after boot', 'ollama', 'llama3.2', ?1, ?1)",
    )
    .bind((chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339())
    .execute(&pool)
    .await
    .expect("seed a run created after boot");

    let app = create_test_app(home.path()).await;
    let recovered = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let (status, detail) = send_empty(&app, Method::GET, "/api/runs/stale-run").await;
            assert_eq!(status, StatusCode::OK);
            // The legacy detail endpoint reads snapshot and events separately.
            // A response concurrent with recovery may contain the old snapshot
            // followed by the new event; wait until both observations agree.
            if detail["snapshot"]["state"] == "failed"
                && detail["events"].as_array().is_some_and(|events| {
                    events
                        .iter()
                        .any(|event| event["eventType"] == "reconciled_after_restart")
                })
            {
                break detail;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("startup recovery should complete");
    assert_eq!(recovered["snapshot"]["state"], "failed");
    let (_, post_boot) = send_empty(&app, Method::GET, "/api/runs/post-boot-run").await;
    assert_eq!(
        post_boot["snapshot"]["state"], "running",
        "the restart sweep leaves runs created after boot alone: {post_boot}"
    );

    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, title, provider, model, created_at, updated_at)
         VALUES ('current-run', 'assistant', 'running', 'Current run', 'ollama', 'llama3.2', ?1, ?1)",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&pool)
    .await
    .expect("seed current run after startup recovery");

    // Switching to a missing provider and back rebuilds the engine. Durable
    // history must still come from the same database/shared runtime services.
    for profile in [Value::Null, json!("offline-ollama")] {
        let (status, _) = send_json(
            &app,
            Method::PATCH,
            "/api/config",
            json!({ "background_model": if profile.is_null() { Value::Null } else { json!({"profile_id": profile, "model": "llama3.2"}) } }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, after_reload) = send_empty(&app, Method::GET, "/api/runs/stale-run").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after_reload, recovered);
    // A second asynchronous startup reconciliation would incorrectly fail a
    // current run. Give background tasks time to execute after provider reload.
    for _ in 0..20 {
        let (status, current) = send_empty(&app, Method::GET, "/api/runs/current-run").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(current["snapshot"]["state"], "running");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        after_reload["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["eventType"] == "reconciled_after_restart")
            .count(),
        1
    );
    pool.close().await;
}

#[tokio::test]
async fn plans_route_lists_graph_work_and_rejects_legacy_definition_posts() {
    let home = tempfile::tempdir().expect("create operator test home");
    let app = create_operator_test_app(home.path()).await;

    let (status, body) = send_operator_json(&app, Method::GET, "/api/plans", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let body: Value = serde_json::from_slice(&body).expect("plan list JSON");
    assert_eq!(body["items"].as_array().expect("plan items").len(), 0);

    let (status, body) = send_operator_json(
        &app,
        Method::POST,
        "/api/plans",
        json!({
            "name": "Legacy workflow",
            "steps": [{"name": "old", "agentId": "software-engineer"}]
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::METHOD_NOT_ALLOWED,
        "{}",
        String::from_utf8_lossy(&body)
    );
}

#[tokio::test]
async fn startup_without_provider_keeps_setup_services_available() {
    let home = tempfile::tempdir().expect("create temp home");
    let app = support::create_test_app(home.path(), vec![]).await;
    let (status, health) = send_empty(&app, Method::GET, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["connection_required"], true);
    assert_eq!(health["chat_ready"], false);
    assert_eq!(health["provider"], "unavailable");
    let (status, config) = send_empty(&app, Method::GET, "/api/config").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config["profiles"], json!([]));
}

#[tokio::test]
async fn offline_app_smoke_covers_core_routes() {
    let home = std::env::temp_dir().join(format!("rushdino-server-smoke-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;

    let (status, health) = send_empty(&app, Method::GET, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["provider"], "ollama");

    let (status, config_before) = send_empty(&app, Method::GET, "/api/config").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config_before["log_level"], "info");
    assert!(config_before.get("gateway").is_none());

    let (status, config_after) = send_json(
        &app,
        Method::PATCH,
        "/api/config",
        json!({ "log_level": "debug" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config_after["log_level"], "debug");

    let (status, created_skill) = send_json(
        &app,
        Method::POST,
        "/api/skills",
        json!({
            "name": "smoke-skill",
            "description": "Smoke suite skill",
            "instructions": "Do smoke-suite work.",
            "tools": ["shell_exec"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created_skill["name"], "smoke-skill");

    let (status, skills) = send_empty(&app, Method::GET, "/api/skills").await;
    assert_eq!(status, StatusCode::OK);
    let skill_names: std::collections::BTreeSet<_> = skills["items"]
        .as_array()
        .expect("skills items")
        .iter()
        .filter_map(|skill| skill["name"].as_str())
        .collect();
    let mut expected: std::collections::BTreeSet<_> = rushdino_common::skills::EMBEDDED_SKILL_FILES
        .iter()
        .filter_map(|(path, _)| path.strip_suffix("/SKILL.md"))
        .collect();
    expected.insert("smoke-skill");
    assert_eq!(skill_names, expected);

    let (status, sessions) = send_empty(&app, Method::GET, "/api/sessions").await;
    assert_eq!(status, StatusCode::OK);
    let session_ids: Vec<&str> = sessions["items"]
        .as_array()
        .expect("session items")
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert_eq!(
        session_ids
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from(["desktop"]),
        "a fresh database has only the desktop conversation"
    );

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sessions")
                .header("content-type", "application/json")
                .body(Body::from(json!({ "title": "Extra" }).to_string()))
                .expect("build request"),
        )
        .await
        .expect("send request");
    assert_eq!(
        response.status(),
        StatusCode::METHOD_NOT_ALLOWED,
        "creating extra sessions is not supported"
    );

    let (status, cron_job) = send_json(
        &app,
        Method::POST,
        "/api/cron",
        json!({
            "name": "Smoke Cron",
            "description": "Offline cron smoke job",
            "schedule": { "kind": "every", "interval_seconds": 3600 },
            "target": {
                "kind": "agent_turn",
                "message": "Summarize smoke coverage",
                "title": "Smoke cron turn"
            },
            "enabled": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cron_job["name"], "Smoke Cron");

    for route in [
        "/api/runs",
        "/api/cron",
        "/api/input-requests",
        "/api/system/summary",
        "/api/system/soul-memory",
        "/api/system/tools",
    ] {
        let (status, _body) = send_empty(&app, Method::GET, route).await;
        assert_eq!(status, StatusCode::OK, "route {route} should be healthy");
    }

    let _ = std::fs::remove_dir_all(home);
}
