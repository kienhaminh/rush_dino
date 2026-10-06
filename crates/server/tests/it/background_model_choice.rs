//! Unattended work derives its provider from the desktop chat: a server that was never told
//! which model to use in the background runs a cron job, a Telegram message and a Workflow on the
//! profile of the last desktop chat request that named one, and on the first profile that
//! resolves when there is none or it is gone.
//!
//! Writes the observed profile per run to `$CARGO_TARGET_TMPDIR/background_model_choice.json`.
//!
//! Failure modes this guards:
//! - a fresh install with a connected provider refuses or stalls background work because no
//!   background model was ever chosen;
//! - Workflows wait forever for a background model instead of running;
//! - background runs ignore the profile picked in the desktop chat;
//! - a chat request without a profile, or a background run, moves the derived profile;
//! - a deleted profile keeps being used, or breaks background work, instead of falling back;
//! - health still reports a separate background readiness.
use crate::support;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{Path as UrlPath, Query, State},
    http::header,
    response::IntoResponse,
    routing::{any, post},
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::net::TcpListener;

const BOT_TOKEN: &str = "123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890";
const API_SECRET: &str = "background-model-choice-secret";
const OWNER_ID: i64 = 118_004_271;

#[derive(Clone, Default)]
struct Fixture {
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    updates: Arc<Mutex<Vec<Value>>>,
}

impl Fixture {
    /// The profile label of the first provider call whose last user message contains `marker`.
    fn profile_for(&self, marker: &str) -> Option<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .find(|(_, body)| last_user(body).contains(marker))
            .map(|(label, _)| label.clone())
    }

    fn workflow_node_profiles(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, body)| system(body).contains("isolated workflow node"))
            .map(|(label, _)| label.clone())
            .collect()
    }
}

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

/// The last user message that is not the per-request runtime context.
fn last_user(body: &Value) -> String {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|message| message["role"] == "user")
        .map(text_of)
        .find(|text| !text.starts_with("[runtime context"))
        .unwrap_or_default()
}

fn system(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|messages| messages.first())
        .map(text_of)
        .unwrap_or_default()
}

fn graph() -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Write a background note",
        "criteria": ["The note is written"],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "a", "capability": "agent", "instructions": "Write the note.",
            "dependsOn": [], "inputs": [], "outputs": ["note"],
            "timeoutSeconds": 60, "maxAttempts": 1,
        }],
    })
}

fn verification(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("verify request JSON");
    let quote = request["inputs"]["outputs"]["a"].clone();
    let criteria: Vec<Value> = request["criteria"]
        .as_array()
        .expect("criteria")
        .iter()
        .map(|criterion| json!({"criterion": criterion, "passed": true, "evidence": [{"nodeId": "a", "quote": quote}]}))
        .collect();
    json!({"passed": true, "criteria": criteria, "summary": "Written."}).to_string()
}

fn sse(delta: Value) -> impl IntoResponse {
    let finish = if delta.get("tool_calls").is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let chunk = json!({"id": "x", "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
    let usage = json!({"id": "x", "object": "chat.completion.chunk", "choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}});
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n"),
    )
}

async fn completions(
    State(fixture): State<Fixture>,
    UrlPath(label): UrlPath<String>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    fixture
        .calls
        .lock()
        .unwrap()
        .push((label.clone(), body.clone()));
    let user = last_user(&body);
    let answered = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|message| !support::is_runtime_context(message))
        .is_some_and(|message| message["role"] == "tool");
    if system(&body).contains("isolated workflow node") {
        let content = if user.contains("Evaluate every success criterion") {
            verification(&user)
        } else {
            "The note.".to_owned()
        };
        return sse(json!({"content": content}));
    }
    if user.contains("DRAFT_PLAN") && !answered {
        return sse(json!({"tool_calls": [{
            "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
            "function": {"name": "workflow", "arguments": json!({"action": "create", "graph": graph()}).to_string()},
        }]}));
    }
    sse(json!({"content": format!("reply from {label}")}))
}

async fn get_me() -> Json<Value> {
    Json(
        json!({"ok": true, "result": {"id": 123_456_789, "is_bot": true, "first_name": "Fixture", "username": "rushdino_fixture_bot"}}),
    )
}

async fn updates_at(fixture: &Fixture, offset: Option<i64>) -> Json<Value> {
    let batch: Vec<Value> = fixture
        .updates
        .lock()
        .unwrap()
        .iter()
        .filter(|update| {
            offset.is_none_or(|offset| update["update_id"].as_i64().unwrap() >= offset)
        })
        .cloned()
        .collect();
    if batch.is_empty() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Json(json!({"ok": true, "result": batch}))
}

async fn get_updates(
    State(fixture): State<Fixture>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    updates_at(
        &fixture,
        query.get("offset").and_then(|value| value.parse().ok()),
    )
    .await
}

async fn get_updates_json(State(fixture): State<Fixture>, Json(body): Json<Value>) -> Json<Value> {
    updates_at(&fixture, body["offset"].as_i64()).await
}

async fn telegram_ok(Json(body): Json<Value>) -> Json<Value> {
    Json(
        json!({"ok": true, "result": {"message_id": 1, "chat": {"id": body["chat_id"]}, "text": body["text"]}}),
    )
}

async fn start_fixture(fixture: Fixture) -> String {
    let app = Router::new()
        .route(&format!("/bot{BOT_TOKEN}/getMe"), any(get_me))
        .route(
            &format!("/bot{BOT_TOKEN}/getUpdates"),
            axum::routing::get(get_updates).post(get_updates_json),
        )
        .route(&format!("/bot{BOT_TOKEN}/sendMessage"), post(telegram_ok))
        .route(
            &format!("/bot{BOT_TOKEN}/setMessageReaction"),
            post(telegram_ok),
        )
        .route(
            &format!("/bot{BOT_TOKEN}/sendChatAction"),
            post(telegram_ok),
        )
        .route("/:label/v1/chat/completions", post(completions))
        .with_state(fixture);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fixture");
    let addr: SocketAddr = listener.local_addr().expect("fixture address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve fixture") });
    format!("http://{addr}")
}

fn profile(id: &str, base: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: format!("{id}-model"),
        base_url: Some(format!("{base}/{id}/v1")),
    }
}

fn write_home(home: &Path, port: u16, base: &str) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.profiles = vec![profile("alpha", base), profile("beta", base)];
    config.security.hmac_auth_enabled = true;
    config.telegram.enabled = false;
    config.telegram.allowed_user_ids = vec![OWNER_ID];
    config.telegram.api_base_url = base.to_owned();
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let mut credentials = CredentialsConfig {
        api_secret: Some(API_SECRET.to_owned()),
        telegram_bot_token: Some(BOT_TOKEN.to_owned()),
        ..Default::default()
    };
    for id in ["alpha", "beta"] {
        credentials.profiles.insert(
            id.to_owned(),
            ProfileSecrets {
                api_key: Some("fixture-key".to_owned()),
                ..Default::default()
            },
        );
    }
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline agent\n---\n\nYou are the offline agent.\n",
    )
    .expect("seed agent");
}

async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve port");
    listener.local_addr().unwrap().port()
}

async fn run_cron(
    api: &support::signed::Signed,
    job: &str,
    fixture: &Fixture,
    marker: &str,
) -> String {
    api.post(&format!("/api/cron/{job}/run"), json!({})).await;
    support::server::wait_until(marker, || async { fixture.profile_for(marker) }).await
}

#[tokio::test]
async fn background_runs_use_the_last_desktop_chat_profile() {
    let fixture = Fixture::default();
    let base = start_fixture(fixture.clone()).await;
    let home = tempfile::tempdir().expect("temp home");
    let port = free_port().await;
    write_home(home.path(), port, &base);
    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    let api = &server.api;

    let health: Value = reqwest::get(format!("{}/healthz", api.base))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["chat_ready"], true, "{health}");
    assert!(health.get("background_ready").is_none(), "{health}");

    let mut observed = Vec::new();
    let cron_job = |marker: &'static str| {
        json!({
            "name": marker,
            "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
            "target": {"kind": "agent_turn", "message": marker},
        })
    };
    let fresh = api.post("/api/cron", cron_job("CRON_FRESH_MARKER")).await;
    let fresh_id = fresh["id"]
        .as_str()
        .or(fresh["job"]["id"].as_str())
        .unwrap()
        .to_owned();
    let profile = run_cron(api, &fresh_id, &fixture, "CRON_FRESH_MARKER").await;
    assert_eq!(
        profile, "alpha",
        "a fresh install runs on the first profile"
    );
    observed.push(json!({"run": "cron, nothing chosen", "profile": profile}));

    api.turn_with(
        "desktop",
        "DESKTOP_BETA_MARKER",
        json!({"profile_id": "beta"}),
    )
    .await;
    assert_eq!(
        fixture.profile_for("DESKTOP_BETA_MARKER").as_deref(),
        Some("beta")
    );
    api.turn("desktop", "DESKTOP_UNPICKED_MARKER").await;
    let unpicked = fixture.profile_for("DESKTOP_UNPICKED_MARKER").unwrap();
    assert_eq!(
        unpicked, "beta",
        "a chat without a profile follows the last pick"
    );
    observed.push(json!({"run": "desktop chat without a profile", "profile": unpicked}));

    let picked = api.post("/api/cron", cron_job("CRON_PICKED_MARKER")).await;
    let picked_id = picked["id"]
        .as_str()
        .or(picked["job"]["id"].as_str())
        .unwrap()
        .to_owned();
    let profile = run_cron(api, &picked_id, &fixture, "CRON_PICKED_MARKER").await;
    assert_eq!(
        profile, "beta",
        "cron follows the last desktop chat profile"
    );
    observed.push(json!({"run": "cron after picking beta", "profile": profile}));

    let (status, _) = api
        .call(
            reqwest::Method::PATCH,
            "/api/config",
            Some(json!({"telegram": {"enabled": true}})),
        )
        .await;
    assert!(status.is_success());
    support::server::wait_until("Telegram connected", || async {
        (api.get("/api/telegram/status").await["state"] == "connected").then_some(())
    })
    .await;
    fixture.updates.lock().unwrap().push(json!({
        "update_id": 1,
        "message": {
            "message_id": 10,
            "chat": {"id": OWNER_ID, "type": "private"},
            "from": {"id": OWNER_ID, "is_bot": false, "first_name": "Owner"},
            "date": 1_790_000_000,
            "text": "TELEGRAM_MARKER",
        }
    }));
    let profile = support::server::wait_until("Telegram run", || async {
        fixture.profile_for("TELEGRAM_MARKER")
    })
    .await;
    assert_eq!(
        profile, "beta",
        "Telegram follows the last desktop chat profile"
    );
    observed.push(json!({"run": "telegram", "profile": profile}));

    let before: Vec<Value> = api.get("/api/workflows").await["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    api.turn("desktop", "DRAFT_PLAN").await;
    let workflow = api.get("/api/workflows").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| !before.iter().any(|b| b["workflowId"] == item["workflowId"]))
        .expect("a drafted workflow")
        .clone();
    let workflow_id = workflow["workflowId"].as_str().unwrap().to_owned();
    api.post(
        &format!("/api/workflows/{workflow_id}/commands"),
        json!({"action": "start", "commandId": "start-background", "expectedVersion": workflow["workflowVersion"]}),
    )
    .await;
    api.wait_for_workflow(&workflow_id, "completed").await;
    let node_profiles = fixture.workflow_node_profiles();
    assert!(
        !node_profiles.is_empty() && node_profiles.iter().all(|label| label == "beta"),
        "workflow nodes ran on {node_profiles:?}"
    );
    observed.push(json!({"run": "workflow", "profile": node_profiles}));

    api.turn("desktop", "DRAFT_PLAN to keep a pin before deleting beta")
        .await;
    let pinned = api.get("/api/workflows").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["workflowId"] != workflow_id)
        .unwrap()
        .clone();

    let (status, body) = api
        .call(reqwest::Method::DELETE, "/api/profiles/beta", None)
        .await;
    assert!(status.is_success(), "delete beta: {status} {body}");
    let calls_before_missing_pin = fixture.workflow_node_profiles().len();
    let pinned_id = pinned["workflowId"].as_str().unwrap();
    api.post(
        &format!("/api/workflows/{pinned_id}/commands"),
        json!({"action": "start", "commandId": "start-missing-pin", "expectedVersion": pinned["workflowVersion"]}),
    )
    .await;
    let unavailable = api.wait_for_workflow(pinned_id, "failed").await;
    assert_eq!(
        unavailable["reason"], "pinned_provider_unavailable",
        "{unavailable}"
    );
    assert_eq!(unavailable["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(
        fixture.workflow_node_profiles().len(),
        calls_before_missing_pin,
        "an unavailable pin must not reach another provider"
    );
    observed.push(json!({"run": "workflow with deleted pinned profile", "result": unavailable}));
    let gone = api.post("/api/cron", cron_job("CRON_DELETED_MARKER")).await;
    let gone_id = gone["id"]
        .as_str()
        .or(gone["job"]["id"].as_str())
        .unwrap()
        .to_owned();
    let profile = run_cron(api, &gone_id, &fixture, "CRON_DELETED_MARKER").await;
    assert_eq!(
        profile, "alpha",
        "a deleted pick falls back to the first profile"
    );
    observed.push(json!({"run": "cron after deleting beta", "profile": profile}));

    support::server::write_artifact(
        "background_model_choice.json",
        &json!({"health": health, "runs": observed}),
    );
}
