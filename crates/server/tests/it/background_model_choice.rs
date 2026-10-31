//! Unattended work runs the model Main chat picked: a fresh install with nothing picked refuses
//! a cron job until a model is chosen, then a cron job, a chat that names no profile and a
//! Telegram message all run on the picked profile, whatever profile another chat named.
//!
//! Writes the observed profile per run to `$CARGO_TARGET_TMPDIR/background_model_choice.json`.
//!
//! Failure modes this guards:
//! - background work runs on a profile and model nobody picked, or sends a profile's key to
//!   another endpoint;
//! - the first pick does not start the engine;
//! - background runs ignore the picked model, or follow a chat that named another profile;
//! - deleting the picked profile keeps using it instead of asking for a new pick;
//! - health still reports a separate background readiness.
use crate::support;
use crate::support::text_of;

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

fn sse(delta: Value) -> impl IntoResponse {
    let chunk = json!({"id": "x", "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": delta, "finish_reason": "stop"}]});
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
async fn background_runs_use_the_model_picked_for_chat() {
    let fixture = Fixture::default();
    let base = start_fixture(fixture.clone()).await;
    let home = tempfile::tempdir().expect("temp home");
    let port = free_port().await;
    write_home(home.path(), port, &base);
    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    let api = &server.api;
    let health = || async {
        reqwest::get(format!("{}/healthz", api.base))
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };

    let fresh = health().await;
    assert_eq!(fresh["chat_ready"], false, "{fresh}");
    assert!(fresh.get("background_ready").is_none(), "{fresh}");

    let mut observed = Vec::new();
    let cron_job = |marker: &'static str| {
        json!({
            "name": marker,
            "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
            "target": {"kind": "agent_turn", "message": marker},
        })
    };
    let create_job = |marker: &'static str| async move {
        let job = api.post("/api/cron", cron_job(marker)).await;
        job["id"]
            .as_str()
            .or(job["job"]["id"].as_str())
            .unwrap()
            .to_owned()
    };
    let (status, unpicked) = api
        .call(
            reqwest::Method::POST,
            "/api/cron",
            Some(cron_job("CRON_FRESH_MARKER")),
        )
        .await;
    assert!(
        !status.is_success(),
        "scheduled with nothing picked: {unpicked}"
    );
    assert!(
        unpicked
            .to_string()
            .contains("Choose a model for alpha in chat first"),
        "{unpicked}"
    );
    assert!(fixture.profile_for("CRON_FRESH_MARKER").is_none());
    observed.push(json!({"run": "scheduling cron, nothing picked", "refused": unpicked}));

    let (status, body) = api
        .call(
            reqwest::Method::PATCH,
            "/api/config",
            Some(json!({"chat_model_choice": {"profile_id": "beta", "model": "beta-model"}})),
        )
        .await;
    assert!(status.is_success(), "pick beta: {status} {body}");
    let picked = health().await;
    assert_eq!(
        picked["chat_ready"], true,
        "the first pick starts the engine: {picked}"
    );

    let job = create_job("CRON_PICKED_MARKER").await;
    let profile = run_cron(api, &job, &fixture, "CRON_PICKED_MARKER").await;
    assert_eq!(profile, "beta", "cron runs the picked profile");
    observed.push(json!({"run": "cron after picking beta", "profile": profile}));

    api.turn_with(
        "desktop",
        "DESKTOP_ALPHA_MARKER",
        json!({"profile_id": "alpha", "model": "alpha-model"}),
    )
    .await;
    assert_eq!(
        fixture.profile_for("DESKTOP_ALPHA_MARKER").as_deref(),
        Some("alpha")
    );
    api.turn("desktop", "DESKTOP_UNNAMED_MARKER").await;
    let unnamed = fixture.profile_for("DESKTOP_UNNAMED_MARKER").unwrap();
    assert_eq!(
        unnamed, "beta",
        "a chat that names no profile runs the pick, not the last chat's profile"
    );
    observed.push(json!({"run": "desktop chat naming no profile", "profile": unnamed}));

    let job = create_job("CRON_AFTER_ALPHA_MARKER").await;
    let profile = run_cron(api, &job, &fixture, "CRON_AFTER_ALPHA_MARKER").await;
    assert_eq!(
        profile, "beta",
        "a chat on another profile does not move cron"
    );
    observed.push(json!({"run": "cron after a chat on alpha", "profile": profile}));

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
    assert_eq!(profile, "beta", "Telegram runs the picked profile");
    observed.push(json!({"run": "telegram", "profile": profile}));

    let (status, body) = api
        .call(reqwest::Method::DELETE, "/api/profiles/beta", None)
        .await;
    assert!(status.is_success(), "delete beta: {status} {body}");
    let (status, gone) = api
        .call(
            reqwest::Method::POST,
            "/api/cron",
            Some(cron_job("CRON_DELETED_MARKER")),
        )
        .await;
    assert!(!status.is_success(), "scheduled on a deleted pick: {gone}");
    assert!(
        gone.to_string()
            .contains("Choose a model for alpha in chat first"),
        "a deleted pick asks for a new one: {gone}"
    );
    assert!(fixture.profile_for("CRON_DELETED_MARKER").is_none());
    observed.push(json!({"run": "cron after deleting beta", "refused": gone}));

    support::server::write_artifact(
        "background_model_choice.json",
        &json!({"health": {"fresh": fresh, "picked": picked}, "runs": observed}),
    );
}
