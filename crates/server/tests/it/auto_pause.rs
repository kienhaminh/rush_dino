//! Failing agents are auto-paused; resuming resets their health without weakening retries.
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{extract::State, http::StatusCode, routing::post, Json};
use rushdino_agent::{agent_message_store::SendMessageOptions, AgentMessageStore};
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
    let provider =
        serve(support::responses_mock::routes(post(always_failing)).with_state(calls.clone()))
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
        model: "gpt-6.2-astra".into(),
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
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let api = Signed::new(serve(app).await, secret);
    api.post(
        "/api/bots",
        json!({
            "name": "inbox-worker",
            "description": "Processes assignments",
            "systemPrompt": "You process assignments.",
            "inboxEnabled": true,
            "create": true,
            "greet": false
        }),
    )
    .await;
    let health = || async {
        api.get("/api/bots").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["slug"] == "inbox-worker")
            .cloned()
            .expect("worker listed")
    };
    // Auto-pause applies to teammate inbox work. Desktop messages start direct runs.
    // Failed replies also wake the heartbeat. Isolate retries from those separate runs.
    sqlx::query("UPDATE heartbeat_settings SET enabled=0 WHERE id=1")
        .execute(state.pool().as_ref())
        .await
        .unwrap();
    let inbox = AgentMessageStore::new(state.pool());
    let sender = api.get("/api/bots/main").await;
    let worker = health().await;
    // Replies cannot trigger a second bot's failure notification and extra HTTP retries.
    let send = |content: String| {
        inbox.send_structured(SendMessageOptions {
            from: sender["id"].as_str().unwrap().to_owned(),
            to: worker["id"].as_str().unwrap().to_owned(),
            content,
            kind: Some("reply".into()),
            ..Default::default()
        })
    };
    for attempt in 1..=3 {
        send(format!("reply {attempt}")).await.unwrap();
        wait_until("agent failure to be counted", || async {
            (health().await["consecutiveFailures"] == attempt).then_some(())
        })
        .await;
    }
    let paused = health().await;
    assert_eq!(paused["pausedReason"], "auto_paused_failures", "{paused}");
    assert_eq!(paused["failingRunIds"].as_array().map(Vec::len), Some(3));
    let when_paused = calls.load(Ordering::SeqCst);
    send("reply while paused".to_owned()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        when_paused,
        "a paused agent reached the provider"
    );
    let resumed = api.post("/api/bots/inbox-worker/resume", json!({})).await;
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
