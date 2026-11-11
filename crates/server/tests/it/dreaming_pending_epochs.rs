//! Pending prompt Epochs apply on operator idle and Dreaming maintenance, not mid-conversation.
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_pending_epochs.json` and related artifacts.
use crate::support;
use crate::support::{
    dreaming::finished,
    server::{open_db, wait_until, write_artifact},
    signed::{serve, Signed},
    text_of,
};

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

const SECRET: &str = "dreaming-pending-epochs-secret";
const SKILL: &str = "pending-epoch-probe";
const MARKER: &str = "PENDING_EPOCH_PROBE_MARKER";
const SHORT: &str = "Pending epoch probe";
const LONG: &str = "Pending epoch probe whose description grew to carry a unique marker";

#[derive(Clone, Default)]
struct Capture {
    requests: Arc<Mutex<Vec<Value>>>,
}

async fn mock_completions(State(capture): State<Capture>, Json(body): Json<Value>) -> String {
    let prompt = (body.to_string().chars().count() as u64 / 4).max(1);
    capture.requests.lock().unwrap().push(body);
    let delta =
        json!({"choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]});
    let usage = json!({
        "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 5, "total_tokens": prompt + 5},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn system_of(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|messages| messages.first())
        .map(text_of)
        .unwrap_or_default()
}

async fn start(home: &Path) -> (Signed, Capture, sqlx::SqlitePool) {
    start_configured(home, |_| {}, false)
        .await
        .0
}

async fn start_with_idle_worker(
    home: &Path,
    idle_minutes: u32,
) -> (Signed, Capture, sqlx::SqlitePool) {
    start_configured(
        home,
        |config| config.prompt.pending_epoch_idle_minutes = idle_minutes,
        true,
    )
    .await
    .0
}

async fn start_configured(
    home: &Path,
    configure: impl FnOnce(&mut AppConfig),
    spawn_idle: bool,
) -> (
    (Signed, Capture, sqlx::SqlitePool),
    rushdino_server::AppState,
) {
    let capture = Capture::default();
    let mock = serve(
        Router::new()
            .merge(support::responses_mock::routes(post(mock_completions)))
            .with_state(capture.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.capabilities.disabled_tools = vec!["skill_search".into(), "skill_load".into()];
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "mock".to_owned(),
        model: "gpt-4.1-mini".to_owned(),
    });
    configure(&mut config);
    let mut credentials = CredentialsConfig::default();
    credentials.api_secret = Some(SECRET.to_owned());
    credentials.profiles.insert(
        "mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let (app, state) = support::build_configured_test_app(home, config, credentials).await;
    if spawn_idle {
        // SAFETY: single-threaded test process; no concurrent server runs.
        unsafe { std::env::set_var("RUSHDINO_IDLE_EPOCH_TICK_SECS", "1") };
        rushdino_server::spawn_idle_pending_epochs(state.runtime.clone());
    }
    let api = Signed::new(serve(app).await, SECRET);
    let pool = open_db(home).await;
    ((api, capture, pool), state)
}

async fn age_out_operator_activity(pool: &sqlx::SqlitePool) {
    let old = (chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339();
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE state IN ('queued','running')")
        .execute(pool)
        .await
        .expect("settle runs");
    sqlx::query("UPDATE messages SET created_at=?1 WHERE conversation_id='desktop'")
        .bind(&old)
        .execute(pool)
        .await
        .expect("age messages");
    sqlx::query("UPDATE runtime_runs SET updated_at=?1")
        .bind(&old)
        .execute(pool)
        .await
        .expect("age runs");
}

fn last_system(capture: &Capture) -> String {
    system_of(
        capture
            .requests
            .lock()
            .unwrap()
            .last()
            .expect("provider request"),
    )
}

async fn upsert_skill(api: &Signed, description: &str) {
    api.post(
        "/api/skills",
        json!({"name": SKILL, "description": description, "instructions": "Probe."}),
    )
    .await;
}

async fn trigger_dream(api: &Signed) {
    let started = api.post("/api/dreams", json!({"scope": "global"})).await;
    let id = started["run"]["id"].as_str().expect("dream id");
    let run = finished(api, id).await;
    assert_ne!(run["status"], "running", "{run}");
}

async fn llm_epoch_id(pool: &sqlx::SqlitePool, trace_id: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT epoch_id FROM trace_spans WHERE trace_id=?1 AND kind='llm_call' AND epoch_id IS NOT NULL LIMIT 1",
    )
    .bind(trace_id)
    .fetch_optional(pool)
    .await
    .expect("epoch on trace")
}

#[tokio::test]
async fn dreaming_pending_epochs() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, capture, pool) = start(home.path()).await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "First turn.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .expect("epoch one")
        .to_owned();

    upsert_skill(&api, LONG).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true
    );

    api.turn("desktop", "Second while pending.").await;
    assert!(
        !last_system(&capture).contains(MARKER),
        "staged change must not reach the model before maintenance"
    );
    assert!(
        last_system(&capture).contains(SHORT),
        "bound epoch prompt still served mid-pending"
    );
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["epochId"],
        epoch_one
    );

    let detail = api.get("/api/conversations/desktop").await;
    let messages = detail["messages"].as_array().expect("messages");
    let trace_id = messages
        .iter()
        .rev()
        .find_map(|m| m["traceId"].as_str())
        .expect("trace on assistant message");

    trigger_dream(&api).await;

    let epoch_two = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .expect("epoch two")
        .to_owned();
    assert_ne!(epoch_one, epoch_two);
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        false
    );

    api.turn("desktop", "Third after maintenance.").await;
    assert!(
        last_system(&capture).contains(LONG),
        "maintenance must apply before the next turn"
    );

    let bound = llm_epoch_id(&pool, trace_id)
        .await
        .expect("earlier turn trace keeps its epoch");
    assert_eq!(bound, epoch_one);

    let history: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_epoch_history WHERE conversation_id='desktop'",
    )
    .fetch_one(&pool)
    .await
    .expect("history count");
    assert!(history >= 2, "prior epochs stay in history for replay");

    write_artifact(
        "dreaming_pending_epochs.json",
        &json!({
            "epochBefore": epoch_one,
            "epochAfter": epoch_two,
            "traceEpochId": bound,
            "historyRows": history,
        }),
    );
}

#[tokio::test]
async fn plan_running_defers_epoch_switch_until_finished() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, _, pool) = start(home.path()).await;

    let project = api.post("/api/projects", json!({"name": "PlanProbe"})).await;
    let project_id = project["id"].as_str().expect("project");

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();

    upsert_skill(&api, LONG).await;
    sqlx::query(
        "INSERT INTO tasks (task_id, owner_id, create_command_id, create_payload_digest, version, title, request, criteria_json, project_id, state, created_at, updated_at, origin_conversation_id) \
         VALUES ('planning-task', 'local', 'cmd', 'digest', 0, 'Plan', 'Plan work', '[]', ?1, 'planning', 'now', 'now', 'desktop')",
    )
    .bind(project_id)
    .execute(&pool)
    .await
    .expect("planning task");

    trigger_dream(&api).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["epochId"],
        epoch_one,
        "epoch must stay while a Plan runs"
    );
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true
    );

    sqlx::query("UPDATE tasks SET state='completed', updated_at='now' WHERE task_id='planning-task'")
        .execute(&pool)
        .await
        .expect("finish plan");

    trigger_dream(&api).await;
    let epoch_two = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(epoch_one, epoch_two);
}

#[tokio::test]
async fn pins_guidance_and_project_context_invalidate_pending() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, _, pool) = start(home.path()).await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm.").await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        false
    );

    api.post(
        "/api/pinned-instructions",
        json!({"text": "Always greet the operator by name."}),
    )
    .await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true,
        "pin change"
    );

    let project = api.post("/api/projects", json!({"name": "PendingProbe"})).await;
    let project_id = project["id"].as_str().expect("project");
    let project_path = project["path"].as_str().expect("path");
    std::fs::write(
        std::path::Path::new(project_path).join("AGENTS.md"),
        "Project instructions pending probe.",
    )
    .expect("agents");
    sqlx::query("UPDATE conversations SET project_id=?1 WHERE id='desktop'")
        .bind(project_id)
        .execute(&pool)
        .await
        .expect("bind project");
    api.call(
        reqwest::Method::PATCH,
        &format!("/api/projects/{project_id}"),
        Some(json!({"description": "touch"})),
    )
    .await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true,
        "project context change"
    );

    sqlx::query(
        "INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, version, created_at, updated_at) \
         VALUES ('probe-guidance', 'global', 'guidance', 'team', 'tone', 'global', 'positive', 'team', 'Keep answers brief.', 'proposed', 1, 'now', 'now')",
    )
    .execute(&pool)
    .await
    .expect("guidance row");
    sqlx::query(
        "INSERT INTO dream_runs (id, scope, status, trigger, tokens, started_at, finished_at) \
         VALUES ('dream-x', 'global', 'completed', 'manual', 0, 'now', 'now')",
    )
    .execute(&pool)
    .await
    .expect("dream run");
    sqlx::query(
        "INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, inputs_json, base_version, text, detail_json, evidence_json, status, created_at) \
         VALUES ('chg-guidance', 'dream-x', 'global', 'add', 'probe-guidance', '[]', 1, 'Keep answers brief.', '{}', '[]', 'proposed', 'now')",
    )
    .execute(&pool)
    .await
    .expect("dream change");
    api.call(
        reqwest::Method::POST,
        "/api/dreams/journal/chg-guidance/approve",
        Some(json!({"expectedVersion": 1})),
    )
    .await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true,
        "guidance approval invalidates pending cache"
    );
}

#[tokio::test]
async fn idle_applies_pending_epochs_without_dreaming() {
    let home = tempfile::tempdir().expect("temp home");
    let ((api, capture, pool), _state) = start_configured(
        home.path(),
        |config| config.prompt.pending_epoch_idle_minutes = 0,
        true,
    )
    .await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();

    upsert_skill(&api, LONG).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true
    );
    age_out_operator_activity(&pool).await;
    assert!(
        rushdino_server::idle_activity::operator_idle_for(&pool, chrono::Utc::now(), 0)
            .await
            .expect("idle check"),
        "operator activity should read idle after aging timestamps"
    );
    wait_until("idle worker pending epoch apply", || async {
        let pending = api.get("/api/conversations/desktop?pending=true").await;
        (pending["pendingChanges"] == false
            && pending["epochId"].as_str() != Some(epoch_one.as_str()))
        .then_some(())
    })
    .await;

    api.turn("desktop", "After idle apply.").await;
    assert!(
        last_system(&capture).contains("unique marker"),
        "idle maintenance must load the edited skill before the turn"
    );

    write_artifact(
        "idle_pending_epochs.json",
        &json!({"epochBefore": epoch_one, "appliedWithoutDream": true}),
    );
}

#[tokio::test]
async fn idle_defers_while_plan_runs() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, _, pool) = start_with_idle_worker(home.path(), 0).await;
    let project = api.post("/api/projects", json!({"name": "IdlePlanProbe"})).await;
    let project_id = project["id"].as_str().expect("project");

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();
    upsert_skill(&api, LONG).await;
    sqlx::query(
        "INSERT INTO tasks (task_id, owner_id, create_command_id, create_payload_digest, version, title, request, criteria_json, project_id, state, created_at, updated_at, origin_conversation_id) \
         VALUES ('idle-plan-task', 'local', 'cmd', 'digest', 0, 'Plan', 'Plan work', '[]', ?1, 'planning', 'now', 'now', 'desktop')",
    )
    .bind(project_id)
    .execute(&pool)
    .await
    .expect("planning task");
    age_out_operator_activity(&pool).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["epochId"],
        epoch_one,
        "idle worker must not rebind while a Plan runs"
    );
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true
    );
}

#[tokio::test]
async fn idle_and_dreaming_apply_is_idempotent() {
    let home = tempfile::tempdir().expect("temp home");
    let ((api, _, pool), _state) = start_configured(
        home.path(),
        |config| config.prompt.pending_epoch_idle_minutes = 0,
        true,
    )
    .await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();
    upsert_skill(&api, LONG).await;
    age_out_operator_activity(&pool).await;

    wait_until("idle pending epoch apply", || async {
        let pending = api.get("/api/conversations/desktop?pending=true").await;
        (pending["pendingChanges"] == false
            && pending["epochId"].as_str() != Some(epoch_one.as_str()))
        .then_some(())
    })
    .await;
    let epoch_idle = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(epoch_one, epoch_idle);
    let history_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_epoch_history WHERE conversation_id='desktop'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    trigger_dream(&api).await;

    let epoch_after = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(epoch_idle, epoch_after);
    let history_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_epoch_history WHERE conversation_id='desktop'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        history_before, history_after,
        "Dreaming must not create a second Epoch after idle already applied"
    );

    write_artifact(
        "idle_dream_idempotent_epochs.json",
        &json!({
            "epochAfterIdle": epoch_idle,
            "historyRows": history_after,
        }),
    );
}
