//! A cron job run while the kill switch is engaged is blocked before it allocates a
//! conversation, calls the provider or routes a model.
//!
//! Writes `cron_killed_run.json` to `$CARGO_TARGET_TMPDIR`.
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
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
    signed::OwnedServer,
};
use crate::trace_autonomous::{text, text_of, SECRET};

const TARGET: &str = "cron target that fails until healed";

#[derive(Default)]
struct Mock {
    target_calls: AtomicUsize,
    healed: AtomicBool,
    target_models: Mutex<Vec<String>>,
}

async fn mock_completions(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    if last_user.contains(TARGET) {
        mock.target_calls.fetch_add(1, Ordering::Relaxed);
        mock.target_models
            .lock()
            .unwrap()
            .push(body["model"].as_str().unwrap_or_default().to_owned());
        if mock.healed.load(Ordering::Relaxed) {
            return text("cron done");
        }
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"message": "mock refusal", "type": "invalid_request_error"}})),
        )
            .into_response();
    }
    text("ok")
}

/// Engages the kill switch, then runs one cron job over HTTP. The run must be blocked before it
/// allocates a conversation, calls the provider, or asks Jev to route a model; after release the
/// same job runs on Main's default model without asking Jev.
#[tokio::test]
async fn a_killed_cron_run_is_blocked_before_conversation_provider_or_model_routing() {
    let home = tempfile::tempdir().expect("temp home");
    let routing = Arc::new(AtomicUsize::new(0));
    let jev = OwnedServer::start(
        Router::new()
            .route(
                "/jev",
                post(
                    |State(calls): State<Arc<AtomicUsize>>, Json(body): Json<Value>| async move {
                        // Count only routing for the cron target, not the chat turn.
                        if body["questions"].get("model_tier").is_some()
                            && body["state"]["query"]
                                .as_str()
                                .is_some_and(|query| query.contains(TARGET))
                        {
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
            .merge(crate::support::responses_mock::routes(post(
                mock_completions,
            )))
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
        base_url: Some(format!("{}/v1", provider.base)),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "cron-guard".into(),
        model: "gpt-6-astra".into(),
    });
    config.agent.jev = true;
    config.agent.model_selection = rushdino_common::config::ModelSelection::Auto;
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
                "target": {
                    "kind": "agent_turn", "message": TARGET,
                    "conversation_id": "denied-cron-conversation", "title": "Guarded digest"
                },
                "enabled": false
            }),
        )
        .await;
    let id = cron["id"].as_str().expect("cron id");
    server
        .api
        .post("/api/system/kill-switch", json!({"engaged": true}))
        .await;

    let http = server
        .api
        .post(&format!("/api/cron/{id}/run"), json!({}))
        .await;
    let killed = server.api.get(&format!("/api/cron/{id}")).await;
    let routing_while_killed = routing.load(Ordering::Relaxed);
    let calls_while_killed = mock.target_calls.load(Ordering::Relaxed);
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
    pool.close().await;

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
        "cron_killed_run.json",
        &json!({
            "http": http, "killed": killed, "released": released, "receipts": receipts,
            "allocatedConversationsWhileKilled": allocated,
            "routingWhileKilled": routing_while_killed,
            "routingAfterRelease": routing.load(Ordering::Relaxed),
            "targetCallsWhileKilled": calls_while_killed,
            "targetCallsAfterRelease": mock.target_calls.load(Ordering::Relaxed)
        }),
    );
    server.kill().await;

    let blocked = killed["runs"].as_array().expect("cron receipts");
    assert_eq!(blocked.len(), 1, "the HTTP run: {killed}");
    for run in blocked {
        assert_eq!(run["status"], "blocked", "{run}");
        assert!(run["completedAt"].is_string(), "{run}");
        assert!(run["sessionId"].is_null(), "{run}");
        assert!(
            run["error"]
                .as_str()
                .is_some_and(|error| error.contains("halted")),
            "{run}"
        );
    }
    assert_eq!(killed["job"]["consecutiveFailures"], 0, "{killed}");
    assert!(http["sessionId"].is_null(), "{http}");
    assert_eq!(allocated, 0, "denied run allocated a conversation");
    assert_eq!(calls_while_killed, 0, "killed cron called the provider");
    assert_eq!(routing_while_killed, 0, "killed cron reached Jev");

    assert_eq!(
        routing.load(Ordering::Relaxed),
        0,
        "released Main cron must not ask Jev to choose its model"
    );
    assert_eq!(mock.target_calls.load(Ordering::Relaxed), 1);
    assert_eq!(*mock.target_models.lock().unwrap(), ["gpt-6.1-terra"]);
    let runs = receipts["items"].as_array().expect("cron receipts");
    assert_eq!(runs.len(), 2, "{receipts}");
    assert_eq!(
        runs.iter().filter(|run| run["status"] == "blocked").count(),
        1,
        "{receipts}"
    );
    assert!(runs.iter().any(|run| run["status"] == "ok"), "{receipts}");
}
