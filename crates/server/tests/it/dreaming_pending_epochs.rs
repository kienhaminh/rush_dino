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
    start_configured(home, |_| {}).await.0
}

async fn start_configured(
    home: &Path,
    configure: impl FnOnce(&mut AppConfig),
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
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        typesafe_api_key: config.agent.jev.then(|| "test-evaluator".to_owned()),
        ..Default::default()
    };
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
    let api = Signed::new(serve(app).await, SECRET);
    let pool = open_db(home).await;
    ((api, capture, pool), state)
}

async fn age_out_operator_activity(pool: &sqlx::SqlitePool) {
    let old = (chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339();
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

async fn idle_scan(state: &rushdino_server::AppState) {
    rushdino_server::run_pending_epochs_for_tests(
        state,
        chrono::Utc::now() - chrono::Duration::hours(2),
    )
    .await
    .expect("idle epoch scan");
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

async fn trigger_dream(api: &Signed) -> Value {
    let started = api.post("/api/dreams", json!({"scope": "global"})).await;
    let id = started["run"]["id"].as_str().expect("dream id");
    let run = finished(api, id).await;
    assert_ne!(run["status"], "running", "{run}");
    run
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
    let ((api, capture, pool), state) =
        start_configured(home.path(), |config| config.agent.jev = true).await;
    let evaluator = serve(
        Router::new()
            .route("/jev", post(support::dreaming::jev))
            .with_state(support::dreaming::Jev::default()),
    )
    .await;
    state
        .set_jev_for_tests(
            rushdino_common::jev::JevClient::with_endpoint("test", format!("{evaluator}/jev"))
                .unwrap(),
        )
        .await
        .unwrap();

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
        !last_system(&capture).contains(LONG),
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

    let dream = trigger_dream(&api).await;
    assert_eq!(dream["status"], "completed", "{dream}");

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
async fn unfinished_plan_defers_epoch_switch_until_finished() {
    let home = tempfile::tempdir().expect("temp home");
    let (api, _, pool) = start(home.path()).await;

    let project = api
        .post("/api/projects", json!({"name": "PlanProbe"}))
        .await;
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
         VALUES ('planning-task', 'local', 'cmd', 'digest', 0, 'Plan', 'Plan work', '[]', ?1, 'needs_attention', 'now', 'now', 'desktop')",
    )
    .bind(project_id)
    .execute(&pool)
    .await
    .expect("unfinished plan awaiting operator input");

    trigger_dream(&api).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["epochId"],
        epoch_one,
        "an unfinished Plan keeps its Epoch even while awaiting operator input"
    );
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        true
    );

    sqlx::query(
        "UPDATE tasks SET state='completed', updated_at='now' WHERE task_id='planning-task'",
    )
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
    let ((api, _, pool), state) = start_configured(home.path(), |_| {}).await;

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
    age_out_operator_activity(&pool).await;
    idle_scan(&state).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        false
    );

    let workspace = home.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let project = api
        .post(
            "/api/projects",
            json!({"name": "PendingProbe", "path": workspace}),
        )
        .await;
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
    idle_scan(&state).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["pendingChanges"],
        false
    );

    sqlx::query(
        "INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, version, created_at, updated_at) \
         VALUES ('probe-guidance', 'global', 'guidance', 'team', 'tone', 'project:' || ?1, 'positive', 'project', 'Keep answers brief.', 'proposed', 1, 'now', 'now')",
    )
    .bind(project_id)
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
    idle_scan(&state).await;
    let prompt: String = sqlx::query_scalar(
        "SELECT e.layers_json FROM prompt_epochs e JOIN conversation_epochs c ON c.epoch_id=e.id WHERE c.conversation_id='desktop'",
    ).fetch_one(&pool).await.unwrap();
    assert!(prompt.contains("Keep answers brief."));
    assert!(prompt.contains("Project instructions pending probe."));
    assert!(prompt.contains("Always greet the operator by name."));
}

#[tokio::test]
async fn deferred_dream_preserves_pending_epoch() {
    let home = tempfile::tempdir().unwrap();
    let (api, _, _) = start(home.path()).await;
    api.turn("desktop", "First.").await;
    api.turn(
        "desktop",
        "Follow-up requiring unavailable feedback evaluation.",
    )
    .await;
    let before = api.get("/api/conversations/desktop").await;
    upsert_skill(&api, LONG).await;
    let dream = trigger_dream(&api).await;
    assert_eq!(dream["status"], "deferred", "{dream}");
    let after = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after["epochId"], before["epochId"]);
    assert_eq!(after["pendingChanges"], true);
}

#[tokio::test]
async fn finishing_dream_uses_the_current_engine_after_reload() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    let home = tempfile::tempdir().unwrap();
    let ((api, _, pool), state) =
        start_configured(home.path(), |config| config.agent.jev = true).await;
    let armed = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let evaluator = serve(Router::new().route(
        "/jev",
        post({
            let (armed, entered, release) = (armed.clone(), entered.clone(), release.clone());
            move |body: Json<Value>| {
                let (armed, entered, release) = (armed.clone(), entered.clone(), release.clone());
                async move {
                    if armed.swap(false, Ordering::SeqCst) {
                        entered.notify_one();
                        release.notified().await;
                    }
                    support::dreaming::jev(State(support::dreaming::Jev::default()), body).await
                }
            }
        }),
    ))
    .await;
    state
        .set_jev_for_tests(
            rushdino_common::jev::JevClient::with_endpoint("test", format!("{evaluator}/jev"))
                .unwrap(),
        )
        .await
        .unwrap();
    api.turn("desktop", "First.").await;
    api.turn("desktop", "Follow-up.").await;
    upsert_skill(&api, LONG).await;
    armed.store(true, Ordering::SeqCst);
    let started = api.post("/api/dreams", json!({"scope": "global"})).await;
    tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified())
        .await
        .unwrap();

    let path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&path).unwrap();
    config.capabilities.disabled_tools.clear();
    config.save_to_path(&path).unwrap();
    rushdino_server::refresh_engine_provider(&state)
        .await
        .unwrap();
    age_out_operator_activity(&pool).await;
    idle_scan(&state).await;
    let current = api.get("/api/conversations/desktop").await;
    release.notify_one();
    let dream = finished(&api, started["run"]["id"].as_str().unwrap()).await;
    assert_eq!(dream["status"], "completed", "{dream}");
    let after = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(
        after["epochId"], current["epochId"],
        "a retired engine must not republish its obsolete capability snapshot"
    );
    assert_eq!(after["pendingChanges"], false);
}

#[tokio::test]
async fn snapshot_read_failure_defers_until_complete_inputs_are_available() {
    let home = tempfile::tempdir().unwrap();
    let ((api, _, pool), state) = start_configured(home.path(), |_| {}).await;
    let workspace = home.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::write(
        workspace.join("AGENTS.md"),
        "Required project instructions.",
    )
    .unwrap();
    let project = api
        .post(
            "/api/projects",
            json!({"name": "ReadFailure", "path": workspace}),
        )
        .await;
    api.turn("desktop", "Warm.").await;
    sqlx::query("UPDATE conversations SET project_id=?1 WHERE id='desktop'")
        .bind(project["id"].as_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    api.post("/api/conversations/desktop/refresh-prompt", json!({}))
        .await;
    age_out_operator_activity(&pool).await;
    let before = api.get("/api/conversations/desktop").await;
    upsert_skill(&api, LONG).await;
    sqlx::query("ALTER TABLE project_folders RENAME TO unavailable_project_folders")
        .execute(&pool)
        .await
        .unwrap();
    idle_scan(&state).await;
    assert_eq!(
        api.get("/api/conversations/desktop").await["epochId"],
        before["epochId"],
        "an unavailable required input must not become instruction removal"
    );
    sqlx::query("ALTER TABLE unavailable_project_folders RENAME TO project_folders")
        .execute(&pool)
        .await
        .unwrap();
    idle_scan(&state).await;
    let after = api.get("/api/conversations/desktop?pending=true").await;
    assert_ne!(after["epochId"], before["epochId"]);
    assert_eq!(after["pendingChanges"], false);
    let prompt: String = sqlx::query_scalar(
        "SELECT e.layers_json FROM prompt_epochs e JOIN conversation_epochs c ON c.epoch_id=e.id WHERE c.conversation_id='desktop'",
    ).fetch_one(&pool).await.unwrap();
    assert!(prompt.contains("Required project instructions."));
    assert!(prompt.contains(LONG));
}

#[tokio::test]
async fn maintenance_preserves_execution_owned_and_foreign_bindings() {
    let home = tempfile::tempdir().unwrap();
    let ((api, _, pool), state) = start_configured(home.path(), |_| {}).await;
    api.turn("desktop", "Warm.").await;
    let before = api.get("/api/conversations/desktop").await;
    for (id, kind, owner, source, variant) in [
        ("agent-owned", "agent", "local", "agent", "operator"),
        ("foreign", "user", "another-owner", "web", "operator"),
        (
            "workflow-owned",
            "user",
            "local",
            "workflow_session",
            "operator",
        ),
        ("agent-turn", "user", "local", "web", "agent_turn"),
    ] {
        sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES (?1,?1,?2,?3,?4,'now','now')")
            .bind(id).bind(kind).bind(owner).bind(source).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO conversation_epochs (conversation_id,epoch_id,bound_at,variant) SELECT ?1,epoch_id,bound_at,?2 FROM conversation_epochs WHERE conversation_id='desktop'")
            .bind(id).bind(variant).execute(&pool).await.unwrap();
    }
    upsert_skill(&api, LONG).await;
    age_out_operator_activity(&pool).await;
    idle_scan(&state).await;
    assert_ne!(
        api.get("/api/conversations/desktop").await["epochId"],
        before["epochId"]
    );
    trigger_dream(&api).await;
    let excluded: Vec<String> = sqlx::query_scalar(
        "SELECT epoch_id FROM conversation_epochs WHERE conversation_id!='desktop'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(excluded.len(), 4);
    assert!(excluded
        .iter()
        .all(|id| Some(id.as_str()) == before["epochId"].as_str()));
}

#[tokio::test]
async fn idle_applies_pending_epochs_without_dreaming() {
    let home = tempfile::tempdir().expect("temp home");
    let ((api, capture, pool), state) = start_configured(home.path(), |_| {}).await;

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
    idle_scan(&state).await;
    assert_eq!(
        api.get("/api/conversations/desktop?pending=true").await["epochId"],
        epoch_one,
        "recent operator activity must postpone refresh"
    );
    age_out_operator_activity(&pool).await;
    idle_scan(&state).await;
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
    let ((api, _, pool), state) = start_configured(home.path(), |_| {}).await;
    let project = api
        .post("/api/projects", json!({"name": "IdlePlanProbe"}))
        .await;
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
    idle_scan(&state).await;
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
async fn idle_waits_for_receipts_and_recovers_after_bad_configuration() {
    let home = tempfile::tempdir().expect("temp home");
    let ((api, _, pool), state) = start_configured(home.path(), |_| {}).await;
    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm.").await;
    upsert_skill(&api, LONG).await;
    age_out_operator_activity(&pool).await;
    let original = api.get("/api/conversations/desktop").await;

    rushdino_server::run_pending_epochs_for_tests(&state, chrono::Utc::now())
        .await
        .expect("fresh server observes its own idle window");
    assert_eq!(
        api.get("/api/conversations/desktop").await["epochId"],
        original["epochId"]
    );

    let config_path = home.path().join("config.toml");
    let config = std::fs::read(&config_path).unwrap();
    std::fs::write(&config_path, "invalid = [").unwrap();
    assert!(rushdino_server::run_pending_epochs_for_tests(
        &state,
        chrono::Utc::now() - chrono::Duration::hours(2)
    )
    .await
    .is_err());
    std::fs::write(&config_path, config).unwrap();

    let old = (chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339();
    sqlx::query("INSERT INTO telegram_updates (bot_id, update_id, conversation_id, state, created_at, updated_at) VALUES (1, 1, 'desktop', 'received', ?1, ?1)")
        .bind(&old).execute(&pool).await.unwrap();
    idle_scan(&state).await;
    trigger_dream(&api).await;
    assert_eq!(
        api.get("/api/conversations/desktop").await["epochId"],
        original["epochId"],
        "an unprocessed receipt reserves the old Epoch"
    );

    sqlx::query("UPDATE telegram_updates SET state='completed', updated_at=?1")
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
    idle_scan(&state).await;
    assert_eq!(
        api.get("/api/conversations/desktop").await["epochId"],
        original["epochId"],
        "recent receipt activity restarts the idle window"
    );

    sqlx::query("UPDATE telegram_updates SET updated_at=?1")
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
    idle_scan(&state).await;
    let updated = api.get("/api/conversations/desktop?pending=true").await;
    assert_ne!(updated["epochId"], original["epochId"]);
    assert_eq!(updated["pendingChanges"], false);
    assert_eq!(
        updated["messages"], original["messages"],
        "maintenance leaves the transcript untouched"
    );
}

#[tokio::test]
async fn idle_and_dreaming_apply_is_idempotent() {
    let home = tempfile::tempdir().expect("temp home");
    let ((api, _, pool), state) = start_configured(home.path(), |_| {}).await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "Warm.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .unwrap()
        .to_owned();
    upsert_skill(&api, LONG).await;
    age_out_operator_activity(&pool).await;
    idle_scan(&state).await;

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
