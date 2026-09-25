mod support;

use std::path::Path;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::{json, Value};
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
            json!({ "default_profile_id": profile }),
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
async fn startup_without_provider_keeps_setup_services_available() {
    let home = tempfile::tempdir().expect("create temp home");
    let app = support::create_test_app(home.path(), vec![]).await;
    let (status, health) = send_empty(&app, Method::GET, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "degraded");
    assert_eq!(health["provider"], "unavailable");
    let (status, config) = send_empty(&app, Method::GET, "/api/config").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config["profiles"], json!([]));
    let (status, auth) = send_empty(&app, Method::GET, "/api/dashboard-auth/status").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(auth["enabled"], false);
}

#[tokio::test]
async fn offline_app_smoke_covers_core_routes() {
    let home = std::env::temp_dir().join(format!("rushdino-server-smoke-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;

    let (status, health) = send_empty(&app, Method::GET, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["provider"], "ollama");

    let (status, auth_status) = send_empty(&app, Method::GET, "/api/dashboard-auth/status").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(auth_status["enabled"], false);

    let (status, config_before) = send_empty(&app, Method::GET, "/api/config").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config_before["gateway"]["webchat"]["enabled"], true);

    let (status, config_after) = send_json(
        &app,
        Method::PATCH,
        "/api/config",
        json!({ "gateway": { "webchat": { "enabled": false } } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config_after["gateway"]["webchat"]["enabled"], false);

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
    assert_eq!(skills["items"].as_array().expect("skills items").len(), 1);

    let (status, sessions) = send_empty(&app, Method::GET, "/api/sessions").await;
    assert_eq!(status, StatusCode::OK);
    let session_ids: Vec<&str> = sessions["items"]
        .as_array()
        .expect("session items")
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert_eq!(
        session_ids,
        vec!["main"],
        "only the main conversation is listed"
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

    let (status, workflows_before) = send_empty(&app, Method::GET, "/api/workflows").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        workflows_before["items"]
            .as_array()
            .expect("workflow items")
            .len(),
        0
    );

    let (status, workflow) = send_json(
        &app,
        Method::POST,
        "/api/workflows",
        json!({
            "name": "Smoke Workflow",
            "description": "Offline smoke workflow",
            "status": "draft",
            "steps": [
                {
                    "name": "Draft step",
                    "instructions": "Inspect the smoke suite.",
                    "agentId": "software-engineer"
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(workflow["name"], "Smoke Workflow");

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
        "/api/gateway/summary",
        "/api/gateway/adapters",
        "/api/approvals",
        "/api/system/summary",
        "/api/system/soul-memory",
        "/api/system/tools",
        "/api/usage/metrics",
    ] {
        let (status, _body) = send_empty(&app, Method::GET, route).await;
        assert_eq!(status, StatusCode::OK, "route {route} should be healthy");
    }

    let _ = std::fs::remove_dir_all(home);
}
