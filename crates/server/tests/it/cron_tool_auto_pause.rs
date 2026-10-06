//! A cron job run from a chat turn's `cron_manage run_now` counts toward the
//! job's auto-pause exactly like `POST /api/cron/:id/run`.
//!
//! Failure modes this guards:
//! - the tool run settles its receipt but never records the failure, so a job
//!   that fails every manual run is never paused;
//! - the tool run records the failure but does not pause the job at the limit;
//! - a successful tool run leaves an earlier failure streak in place.
//!
//! Writes `cron_tool_auto_pause.json` to `$CARGO_TARGET_TMPDIR`.
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};

use crate::support::{
    server::{start_server_with_env, write_artifact},
    signed::{OwnedServer, Signed},
};
use crate::trace_autonomous::{get, post_json, sse, start_app_with, text, text_of, turn, SECRET};

const TARGET: &str = "cron target that fails until healed";

#[derive(Default)]
struct Mock {
    calls: AtomicUsize,
    target_calls: AtomicUsize,
    healed: AtomicBool,
}

async fn mock_completions(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    if last_user.contains(TARGET) {
        mock.target_calls.fetch_add(1, Ordering::Relaxed);
        if mock.healed.load(Ordering::Relaxed) {
            return text("cron done");
        }
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"message": "mock refusal", "type": "invalid_request_error"}})),
        )
            .into_response();
    }
    if last["role"] == "tool" {
        return text("ran it");
    }
    if let Some(job_id) = last_user
        .split("run cron ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
    {
        let call = mock.calls.fetch_add(1, Ordering::Relaxed);
        return sse(json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_cron_run_{call}"), "type": "function",
                "function": {
                    "name": "cron_manage",
                    "arguments": json!({"action": "run_now", "jobId": job_id}).to_string(),
                },
            }]}, "finish_reason": "tool_calls"}],
        }));
    }
    text("ok")
}

#[tokio::test]
async fn cap_denied_tool_and_http_runs_are_blocked_before_allocating_conversation() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Arc::new(Mock::default());
    let base = start_app_with(
        home.path(),
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(mock.clone()),
    )
    .await;
    let api = Signed::new(base, SECRET);
    let created = api
        .post(
            "/api/cron",
            json!({
                "name": "Denied digest",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {
                    "kind": "agent_turn", "message": TARGET,
                    "conversation_id": "denied-cron-conversation", "title": "Denied digest"
                },
                "enabled": false
            }),
        )
        .await;
    let id = created["id"].as_str().expect("cron id");
    api.send(
        reqwest::Method::PATCH,
        "/api/config",
        json!({"limits": {"daily_usd_global": 0.0}}),
    )
    .await;

    let http = api.post(&format!("/api/cron/{id}/run"), json!({})).await;
    api.turn("desktop", &format!("run cron {id} now")).await;
    let detail = api.get(&format!("/api/cron/{id}")).await;
    let runs = detail["runs"].as_array().expect("cron receipts");
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        home.path().join("data.db").display()
    ))
    .await
    .expect("open disposable database");
    let allocated: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversations WHERE id = 'denied-cron-conversation'",
    )
    .fetch_one(&pool)
    .await
    .expect("count cron conversations");
    write_artifact(
        "cron_tool_cap_denial.json",
        &json!({"http": http, "cron": detail, "allocatedConversations": allocated}),
    );

    assert_eq!(runs.len(), 2, "{detail}");
    for run in runs {
        assert_eq!(run["status"], "blocked", "{run}");
        assert!(run["completedAt"].is_string(), "{run}");
        assert!(run["sessionId"].is_null(), "{run}");
        assert!(
            run["error"]
                .as_str()
                .is_some_and(|error| error.contains("budget_exceeded")),
            "{run}"
        );
    }
    assert_eq!(detail["job"]["consecutiveFailures"], 0, "{detail}");
    assert!(http["sessionId"].is_null(), "{http}");
    assert_eq!(mock.target_calls.load(Ordering::Relaxed), 0);
    assert_eq!(allocated, 0, "denied run allocated a conversation");
}

#[tokio::test]
async fn a_killed_cron_run_does_not_route_its_model() {
    let home = tempfile::tempdir().expect("temp home");
    let routing = Arc::new(AtomicUsize::new(0));
    let jev = OwnedServer::start(
        Router::new()
            .route(
                "/jev",
                post(
                    |State(calls): State<Arc<AtomicUsize>>, Json(body): Json<Value>| async move {
                        if body["questions"].get("model_tier").is_some() {
                            calls.fetch_add(1, Ordering::Relaxed);
                        }
                        Json(json!({"answers": {
                            "model_tier": {"type": "choice", "choice": "deep"},
                            "reasoning_effort": {"type": "choice", "choice": "high"}
                        }}))
                    },
                ),
            )
            .with_state(routing.clone()),
    )
    .await;
    let mock = Arc::new(Mock {
        healed: AtomicBool::new(true),
        ..Default::default()
    });
    let provider = OwnedServer::start(
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(mock.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("create home");
    let mut config = rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml"))
        .expect("load config");
    config.profiles = vec![rushdino_common::config::ProviderProfile {
        id: "cron-guard".into(),
        name: "cron-guard".into(),
        provider_kind: rushdino_common::config::Provider::OpenAI,
        auth_method: rushdino_common::config::AuthMethod::ApiKey,
        default_model: "gpt-6-astra".into(),
        base_url: Some(format!("{}/v1", provider.base)),
    }];
    config.security.hmac_auth_enabled = true;
    config.knowledge_graph.enabled = false;
    config.port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("address")
        .port();
    config
        .save_to_path(&home.path().join("config.toml"))
        .expect("save config");
    let mut credentials = rushdino_common::CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        typesafe_api_key: Some("cron-routing-key".into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "cron-guard".into(),
        rushdino_common::config::ProfileSecrets {
            api_key: Some("cron-provider-key".into()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .expect("save credentials");
    let endpoint = format!("{}/jev", jev.base);
    let server = start_server_with_env(
        home.path(),
        config.port,
        SECRET,
        &[("TYPESAFE_ENDPOINT", &endpoint)],
    )
    .await;
    let cron = server
        .api
        .post(
            "/api/cron",
            json!({
                "name": "Guarded digest",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {"kind": "agent_turn", "message": TARGET},
                "enabled": false
            }),
        )
        .await;
    let id = cron["id"].as_str().expect("cron id");
    server
        .api
        .post("/api/system/kill-switch", json!({"engaged": true}))
        .await;
    let killed = server
        .api
        .post(&format!("/api/cron/{id}/run"), json!({}))
        .await;
    let routing_while_killed = routing.load(Ordering::Relaxed);
    let calls_while_killed = mock.target_calls.load(Ordering::Relaxed);
    server
        .api
        .post("/api/system/kill-switch", json!({"engaged": false}))
        .await;
    let released = server
        .api
        .post(&format!("/api/cron/{id}/run"), json!({}))
        .await;
    let receipts = server.api.get(&format!("/api/cron/{id}/runs")).await;
    write_artifact(
        "cron_killed_model_routing.json",
        &json!({
            "killed": killed, "released": released, "receipts": receipts,
            "routingWhileKilled": routing_while_killed,
            "routingAfterRelease": routing.load(Ordering::Relaxed),
            "targetCallsWhileKilled": calls_while_killed,
            "targetCallsAfterRelease": mock.target_calls.load(Ordering::Relaxed)
        }),
    );
    server.kill().await;

    assert_eq!(routing_while_killed, 0, "killed cron reached Jev");
    assert_eq!(
        routing.load(Ordering::Relaxed),
        1,
        "released cron routes its model"
    );
    assert_eq!(calls_while_killed, 0);
    assert_eq!(mock.target_calls.load(Ordering::Relaxed), 1);
    let runs = receipts["items"].as_array().expect("cron receipts");
    assert_eq!(runs.len(), 2, "{receipts}");
    assert!(
        runs.iter().any(|run| run["status"] == "blocked"),
        "{receipts}"
    );
    assert!(runs.iter().any(|run| run["status"] == "ok"), "{receipts}");
}

async fn job(client: &reqwest::Client, base: &str, id: &str) -> Value {
    get(client, format!("{base}/api/cron/{id}")).await["job"].clone()
}

#[tokio::test]
async fn cron_run_now_from_a_turn_counts_toward_auto_pause() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Arc::new(Mock::default());
    let base = start_app_with(
        home.path(),
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(mock.clone()),
    )
    .await;
    let client = reqwest::Client::new();
    let created = post_json(
        &client,
        format!("{base}/api/cron"),
        json!({
            "name": "Broken digest",
            "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": {"kind": "agent_turn", "message": TARGET, "title": "Broken digest"},
            "enabled": true
        }),
    )
    .await;
    let id = created["id"].as_str().expect("cron id").to_owned();

    let mut counts = Vec::new();
    for _ in 0..3 {
        turn(&base, &format!("run cron {id} now")).await;
        counts.push(job(&client, &base, &id).await["consecutiveFailures"].clone());
    }
    let paused = job(&client, &base, &id).await;

    post_json(&client, format!("{base}/api/cron/{id}/resume"), json!({})).await;
    turn(&base, &format!("run cron {id} now")).await;
    let failed_once = job(&client, &base, &id).await;
    mock.healed.store(true, Ordering::Relaxed);
    turn(&base, &format!("run cron {id} now")).await;
    let recovered = job(&client, &base, &id).await;

    write_artifact(
        "cron_tool_auto_pause.json",
        &json!({
            "failureCounts": counts,
            "paused": paused,
            "afterResumeAndOneFailure": failed_once,
            "afterSuccess": recovered,
        }),
    );

    assert_eq!(counts, vec![json!(1), json!(2), json!(3)], "{paused}");
    assert_eq!(paused["pausedReason"], "auto_paused_failures", "{paused}");
    assert_eq!(paused["state"], "paused", "{paused}");
    assert_eq!(failed_once["consecutiveFailures"], 1, "{failed_once}");
    assert_eq!(recovered["consecutiveFailures"], 0, "{recovered}");
    assert_eq!(recovered["pausedReason"], Value::Null, "{recovered}");
}
