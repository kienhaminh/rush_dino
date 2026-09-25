use crate::support;

use axum::{body::Body, http::Request};
use rushdino_common::{AppConfig, CredentialsConfig};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt;

const SECRET: &str = "pilot-activation-fixture-secret";

fn config(home: &Path) -> AppConfig {
    let repo = home.join("repository");
    assert!(std::process::Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["init", "--quiet"])
        .arg(&repo)
        .status()
        .unwrap()
        .success());
    let mut config = AppConfig::default();
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.security.hmac_auth_enabled = true;
    config.gateway.telegram.enabled = false;
    config.orchestration = serde_json::from_value(json!({"pilot": {
        "version": 1, "enabled": true, "exclusive": true, "test_mode": true,
        "workspaces": [{"id": "fixture", "root": repo.canonicalize().unwrap(),
            "allowed_base_refs": ["dev"], "editable_paths": ["src"],
            "tests": [{"id": "unit", "argv": ["never-launch"], "cwd": ".", "allowed_env_names": []}],
            "required_toolchains": [], "required_inputs": [], "scope_id": "local", "budget_id": "small", "connection_profile_ids": ["fake"]}],
        "scopes": [{"id": "local", "allowed_operations": ["read", "edit", "test"], "allowed_tools": ["shell"], "network_policy": {"mode": "denied"}}],
        "budgets": [{"id": "small", "max_attempts": 2, "max_tokens": 1000, "max_wall_time_seconds": 60, "max_planning_attempts": 1, "max_active_processes": 1, "max_plan_nodes": 16, "max_output_bytes": 1000000, "max_artifact_bytes": 10000000}],
        "connection_profiles": [{"kind": "fake", "id": "fake"}]
    }})).unwrap();
    config
}

async fn request(
    app: axum::Router,
    method: &str,
    path: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    let bytes = if body.is_null() {
        vec![]
    } else {
        serde_json::to_vec(&body).unwrap()
    };
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(timestamp, &nonce, method, path, &bytes),
    );
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .header(
                    "authorization",
                    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}"),
                )
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

#[tokio::test]
async fn exclusive_activation_is_visible_without_a_provider() {
    let home = tempfile::tempdir().unwrap();
    let app = support::build_test_app(
        home.path(),
        config(home.path()),
        CredentialsConfig {
            api_secret: Some(SECRET.into()),
            ..Default::default()
        },
    )
    .await;
    let (status, body) = request(app, "GET", "/api/orchestration/status", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(body["execution_enabled"], true, "{body}");
    assert_eq!(body["legacy_execution_blocked"], true);
    assert_eq!(body["dispatcher_owned"], true);
    assert_eq!(body["work_dispatch_available"], true);
}

async fn seed_runtime(pool: &sqlx::SqlitePool, state: &str, reason: Option<&str>) {
    sqlx::query("INSERT INTO runtime_runs (id, kind, state, title, provider, model, reason, created_at, updated_at) VALUES ('legacy', 'assistant', ?, 'legacy', 'fixture', 'fixture', ?, 'now', 'now')")
        .bind(state).bind(reason).execute(pool).await.unwrap();
}

#[tokio::test]
async fn unresolved_runs_block_activation_without_being_reconciled() {
    for (state, reason) in [
        ("running", None),
        ("unknown_future_state", None),
        (
            "failed",
            Some("server restarted before the run reached a terminal state"),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let config = config(home.path());
        let pool = rushdino_common::db::init_pool(&config.db_path)
            .await
            .unwrap();
        rushdino_common::db::run_migrations(&pool).await.unwrap();
        seed_runtime(&pool, state, reason).await;
        let app = support::build_test_app(
            home.path(),
            config,
            CredentialsConfig {
                api_secret: Some(SECRET.into()),
                ..Default::default()
            },
        )
        .await;
        let (_, body) = request(app.clone(), "GET", "/api/orchestration/status", Value::Null).await;
        assert_eq!(body["execution_enabled"], false, "{body}");
        assert_eq!(body["execution_reason"], "pilot_legacy_unresolved");
        let (status, denied) = request(app, "POST", "/api/cron/missing/run", Value::Null).await;
        assert_eq!(status, axum::http::StatusCode::BAD_GATEWAY, "{denied}");
        let observed: String =
            sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = 'legacy'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            observed, state,
            "pilot startup must not rewrite legacy evidence"
        );
    }
}

#[tokio::test]
async fn invalid_profiles_never_enable_or_launch_legacy_work() {
    let home = tempfile::tempdir().unwrap();
    let mut config = config(home.path());
    config.orchestration.pilot.as_mut().unwrap().budgets[0].max_attempts = 0;
    let app = support::build_test_app(
        home.path(),
        config,
        CredentialsConfig {
            api_secret: Some(SECRET.into()),
            ..Default::default()
        },
    )
    .await;
    let (status, body) =
        request(app.clone(), "GET", "/api/orchestration/status", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["execution_enabled"], false);
    let (status, body) = request(app, "POST", "/api/cron/missing/run", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::BAD_GATEWAY, "{body}");
}

#[tokio::test]
async fn legacy_http_effects_are_denied_before_lookup_or_file_mutation() {
    let home = tempfile::tempdir().unwrap();
    let app = support::build_test_app(
        home.path(),
        config(home.path()),
        CredentialsConfig {
            api_secret: Some(SECRET.into()),
            ..Default::default()
        },
    )
    .await;
    for (path, body) in [
        ("/api/version/upgrade", Value::Null),
        ("/api/version/restart", Value::Null),
        (
            "/api/files",
            json!({"action":"create","relative_path":"documents/sentinel","content":"unsafe"}),
        ),
    ] {
        let (status, body) = request(app.clone(), "POST", path, body).await;
        assert_eq!(
            status,
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "{path}: {body}"
        );
        assert_eq!(body["code"], "unsupported_in_pilot", "{path}: {body}");
    }
    let (status, _) = request(
        app.clone(),
        "POST",
        "/api/workflows/missing/runs",
        json!({"input":"touch sentinel"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
    // Canonical Work cron is available in pilot, but requires a configured engine.
    let (status, body) = request(app.clone(), "POST", "/api/cron/missing/run", Value::Null).await;
    assert_eq!(status, axum::http::StatusCode::BAD_GATEWAY, "{body}");
    assert!(!home.path().join("documents/sentinel").exists());
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    for table in [
        "runtime_runs",
        "archived_workflow_runs",
        "cron_job_runs",
        "archived_kanban_tasks",
        "agent_messages",
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0, "no legacy rows in {table}");
    }
}

struct ProcessServer {
    child: std::process::Child,
    url: String,
}
impl Drop for ProcessServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ProcessServer {
    async fn start(home: &Path, mut config: AppConfig) -> Self {
        rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        config.host = "127.0.0.1".into();
        config.port = listener.local_addr().unwrap().port();
        config.save_to_path(&home.join("config.toml")).unwrap();
        CredentialsConfig {
            api_secret: Some(SECRET.into()),
            ..Default::default()
        }
        .save_to_path(&home.join("credentials.toml"))
        .unwrap();
        drop(listener);
        let log = std::fs::File::create(home.join(format!("server-{}.log", config.port))).unwrap();
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_rushdino-server"))
            .env_clear()
            .env("HOME", home)
            .env("RUSHDINO_HOME", home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut server = Self {
            child,
            url: format!("http://127.0.0.1:{}", config.port),
        };
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(1))
            .build()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            assert!(
                server.child.try_wait().unwrap().is_none(),
                "fixture server exited early"
            );
            if client
                .get(format!("{}/healthz", server.url))
                .send()
                .await
                .is_ok()
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "fixture server did not start"
            );
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
        server
    }

    async fn status(&self) -> Value {
        let path = "/api/orchestration/status";
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let nonce = uuid::Uuid::new_v4().to_string();
        let signature = compute_hmac(
            SECRET.as_bytes(),
            &canonical_message(timestamp, &nonce, "GET", path, &[]),
        );
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap()
            .get(format!("{}{path}", self.url))
            .header(
                "authorization",
                format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}"),
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn real_processes_exclude_second_owner_and_reacquire_after_exit() {
    let home = tempfile::tempdir().unwrap();
    let config = config(home.path());
    let first = ProcessServer::start(home.path(), config.clone()).await;
    assert_eq!(first.status().await["execution_enabled"], true);
    let pool = rushdino_common::db::init_pool(&config.db_path)
        .await
        .unwrap();
    seed_runtime(&pool, "running", None).await;
    let second = ProcessServer::start(home.path(), config.clone()).await;
    let status = second.status().await;
    assert_eq!(status["execution_enabled"], false, "{status}");
    assert_eq!(status["execution_reason"], "pilot_dispatcher_owned");
    assert_eq!(status["dispatcher_owned"], false);
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = 'legacy'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(state, "running");
    drop(second);
    drop(first);
    // This fixture has no actual legacy child; simulate verified drain by deleting its row.
    sqlx::query("DELETE FROM runtime_runs WHERE id = 'legacy'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(home.path().join(".dispatcher.lock").exists());
    let restarted = ProcessServer::start(home.path(), config).await;
    assert_eq!(restarted.status().await["execution_enabled"], true);
}

#[tokio::test]
async fn running_normal_server_prevents_pilot_takeover() {
    let home = tempfile::tempdir().unwrap();
    let pilot = config(home.path());
    let mut normal = pilot.clone();
    normal.orchestration.pilot = None;
    let _normal_server = ProcessServer::start(home.path(), normal).await;
    let contender = ProcessServer::start(home.path(), pilot).await;
    let status = contender.status().await;
    assert_eq!(status["execution_enabled"], false);
    assert_eq!(status["execution_reason"], "pilot_dispatcher_owned");
}
