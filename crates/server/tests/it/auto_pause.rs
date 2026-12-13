//! Failing agents are auto-paused; resuming resets their health without weakening retries.
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{
    self,
    server::{wait_until, write_artifact},
    signed::{serve, Signed},
};

async fn always_failing(
    State(calls): State<Arc<AtomicUsize>>,
) -> (StatusCode, [(&'static str, &'static str); 1], Json<Value>) {
    calls.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [("retry-after", "0")],
        Json(json!({"type":"error","error":{"type":"api_error","message":"mock outage"}})),
    )
}

#[tokio::test]
async fn failing_agents_are_auto_paused_and_resume_resets_them() {
    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("create home");
    let calls = Arc::new(AtomicUsize::new(0));
    let provider = serve(
        Router::new()
            .route("/v1/responses", post(always_failing))
            .with_state(calls.clone()),
    )
    .await;
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    assert_eq!(config.limits.consecutive_failures_before_pause, 6);
    config.limits.consecutive_failures_before_pause = 3;
    config.profiles = vec![ProviderProfile {
        id: "mock".into(),
        name: "mock".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{provider}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "mock".into(),
        model: "gpt-6.1-terra".into(),
    });
    config.data_dir = home.path().to_owned();
    config.db_path = home.path().join("data.db");
    let secret = "auto-pause-operator-secret";
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "mock".into(),
        ProfileSecrets {
            access_token: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let api = Signed::new(serve(app).await, secret);
    api.post(
        "/api/agents",
        json!({
            "name": "inbox-worker",
            "description": "Processes assignments",
            "systemPrompt": "You process assignments.",
            "inboxEnabled": true,
            "create": true
        }),
    )
    .await;
    let health = || async {
        api.get("/api/agents").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["slug"] == "inbox-worker")
            .cloned()
            .expect("worker listed")
    };
    for attempt in 1..=3 {
        api.post(
            "/api/agents/inbox-worker/assign",
            json!({"message":format!("assignment {attempt}")}),
        )
        .await;
        wait_until("agent failure to be counted", || async {
            (health().await["consecutiveFailures"] == attempt).then_some(())
        })
        .await;
    }
    let paused = health().await;
    assert_eq!(paused["pausedReason"], "auto_paused_failures", "{paused}");
    assert_eq!(paused["failingRunIds"].as_array().map(Vec::len), Some(3));
    let when_paused = calls.load(Ordering::SeqCst);
    api.post(
        "/api/agents/inbox-worker/assign",
        json!({"message":"assignment while paused"}),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        when_paused,
        "a paused agent reached the provider"
    );
    let resumed = api.post("/api/agents/inbox-worker/resume", json!({})).await;
    assert_eq!(resumed["pausedReason"], Value::Null);
    assert_eq!(resumed["consecutiveFailures"], 0);
    // Each failure is a transient provider error, which the server retries once, and each run
    // makes three HTTP attempts (docs/features/team.md, Auto-wake and reply routing).
    assert_eq!(
        when_paused, 18,
        "three failures retain two runs of three attempts each"
    );
    write_artifact(
        "auto_pause.json",
        &json!({"pausedAgent":paused,"resumedAgent":resumed,"providerCalls":when_paused}),
    );
}
