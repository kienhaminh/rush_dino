use crate::support;

use std::path::Path;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    routing::post,
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use tower::util::ServiceExt;

async fn create_test_app(home: &Path) -> axum::Router {
    async fn reply(Json(body): Json<Value>) -> String {
        let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("mock:{}", body["model"])}, "finish_reason": "stop"}]});
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    }
    let upstream =
        support::signed::serve(Router::new().merge(support::responses_mock::routes(post(reply))))
            .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "main-openai".into(),
        name: "Main OpenAI".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{upstream}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("main-openai", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "main-openai".into(),
        ProfileSecrets {
            api_key: Some("main-openai-test-key".into()),
            ..Default::default()
        },
    );
    support::build_test_app(home, config, credentials).await
}

async fn create_operator_test_app(home: &Path) -> axum::Router {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    };
    config.profiles = vec![profile];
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

    // Switching tool evaluation off and back rebuilds the engine. Durable
    // history must still come from the same database/shared runtime services.
    for enabled in [false, true] {
        let (status, _) = send_json(
            &app,
            Method::PATCH,
            "/api/config",
            json!({ "agent": { "tool_evaluation": enabled } }),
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

    let (status, body) = send_operator_json(&app, Method::GET, "/api/workflows", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let body: Value = serde_json::from_slice(&body).expect("workflow list JSON");
    assert_eq!(body["items"].as_array().expect("workflow items").len(), 0);

    let (status, body) = send_operator_json(
        &app,
        Method::POST,
        "/api/workflows",
        json!({
            "name": "Legacy workflow",
            "steps": [{"name": "old", "agentId": "software-engineer"}]
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        String::from_utf8_lossy(&body)
    );
}

#[tokio::test]
async fn offline_app_smoke_covers_core_routes() {
    let home = std::env::temp_dir().join(format!("rushdino-server-smoke-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;

    let (status, health) = send_empty(&app, Method::GET, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["provider"], "openai");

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
