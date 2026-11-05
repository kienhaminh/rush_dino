//! Telegram private-account pairing through the production server, local database,
//! mock Telegram API, and mock model provider. Writes evidence to
//! `$CARGO_TARGET_TMPDIR/telegram_pairing.json`.
//!
//! Acceptance and failure cases:
//! - an authenticated bodyless pairing request connects with no manual destinations;
//! - pending codes are high entropy, expire, replace one another, cancel, and stay out of status;
//! - pair commands from an allowlisted private account, an allowed group, a mismatched sender,
//!   and an unknown user cannot leak into model context or consume another user's code;
//! - only a matching private sender claims once, gets a fixed confirmation, and survives restart;
//! - paired ordinary chat works, revocation blocks queued and later delivery, and connection
//!   fingerprint rotation invalidates pending codes and paired users;
//! - pairing codes do not appear in stored Telegram updates, conversations, pairing status,
//!   or the model provider request.

use crate::support;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    extract::{Query, State},
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{any, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sha2::Digest;
use sqlx::{Row, SqlitePool};
use tokio::net::TcpListener;

const BOT_TOKEN: &str = "123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890";
const ROTATED_TOKEN: &str = "987654321:ZYXWVUTSRQPONMLKJIHGFEDCBAabcdefghi9876543210";
const API_SECRET: &str = "telegram-pairing-e2e-api-secret";
const MANUAL_USER: i64 = 118_004_270;
const PAIRED_USER: i64 = 118_004_271;
const REPLAY_USER: i64 = 118_004_272;
const SECOND_PAIRED_USER: i64 = 118_004_273;
const GROUP_CHAT: i64 = -1_001_234_567_890;
const EXPIRED_PAIRING_AT: &str = "2000-01-01T00:00:00Z";

#[derive(Clone)]
struct TelegramApi {
    updates: Arc<Mutex<Vec<Value>>>,
    offsets: Arc<Mutex<Vec<Option<i64>>>>,
    sent: Arc<Mutex<Vec<Value>>>,
    send_attempts: Arc<AtomicUsize>,
    fail_sends_left: Arc<AtomicUsize>,
    provider_requests: Arc<Mutex<Vec<Value>>>,
    notify: Arc<tokio::sync::Notify>,
}

impl TelegramApi {
    fn new() -> Self {
        Self {
            updates: Arc::default(),
            offsets: Arc::default(),
            sent: Arc::default(),
            send_attempts: Arc::default(),
            fail_sends_left: Arc::default(),
            provider_requests: Arc::default(),
            notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    fn push(&self, update: Value) {
        self.updates.lock().unwrap().push(update);
        self.notify.notify_one();
    }

    fn push_duplicate(&self, update: Value) {
        let mut updates = self.updates.lock().unwrap();
        updates.push(update.clone());
        updates.push(update);
        drop(updates);
        self.notify.notify_one();
    }

    fn updates_at(&self, offset: Option<i64>) -> Vec<Value> {
        self.updates
            .lock()
            .unwrap()
            .iter()
            .filter(|update| {
                offset
                    .is_none_or(|offset| update["update_id"].as_i64().unwrap_or_default() >= offset)
            })
            .cloned()
            .collect()
    }

    fn sent(&self) -> Vec<Value> {
        self.sent.lock().unwrap().clone()
    }

    fn offsets(&self) -> Vec<Option<i64>> {
        self.offsets.lock().unwrap().clone()
    }

    fn provider_requests(&self) -> Vec<Value> {
        self.provider_requests.lock().unwrap().clone()
    }

    fn fail_next_send(&self) {
        self.fail_sends_left.store(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
struct FixtureState {
    telegram: TelegramApi,
}

fn private_update(update_id: i64, sender_id: i64, text: &str) -> Value {
    json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id * 10,
            "chat": {"id": sender_id, "type": "private"},
            "from": {
                "id": sender_id,
                "is_bot": false,
                "first_name": format!("Fixture {sender_id}"),
                "username": format!("fixture_{sender_id}")
            },
            "date": 1_790_000_000,
            "text": text
        }
    })
}

fn mismatched_private_update(update_id: i64, chat_id: i64, sender_id: i64, text: &str) -> Value {
    let mut update = private_update(update_id, chat_id, text);
    update["message"]["from"]["id"] = json!(sender_id);
    update["message"]["from"]["username"] = json!(format!("fixture_{sender_id}"));
    update
}

fn anonymous_private_update(update_id: i64, user_id: i64, text: &str) -> Value {
    let mut update = private_update(update_id, user_id, text);
    update["message"]["sender_chat"] = json!({"id": user_id, "type": "channel"});
    update
}

fn group_update(update_id: i64, text: &str) -> Value {
    json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id * 10,
            "chat": {"id": GROUP_CHAT, "type": "supergroup", "title": "Pairing E2E"},
            "from": {
                "id": PAIRED_USER,
                "is_bot": false,
                "first_name": "Group Fixture",
                "username": "group_fixture"
            },
            "date": 1_790_000_000,
            "text": text
        }
    })
}

async fn get_me() -> Json<Value> {
    Json(json!({
        "ok": true,
        "result": {
            "id": 123_456_789,
            "is_bot": true,
            "first_name": "RushDino Pairing Fixture",
            "username": "rushdino_fixture_bot"
        }
    }))
}

async fn get_updates(
    State(fixture): State<FixtureState>,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    update_response(
        &fixture.telegram,
        query.get("offset").and_then(|value| value.parse().ok()),
    )
    .await
}

async fn get_updates_json(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    update_response(&fixture.telegram, body["offset"].as_i64()).await
}

async fn update_response(api: &TelegramApi, offset: Option<i64>) -> impl IntoResponse {
    api.offsets.lock().unwrap().push(offset);
    let notified = api.notify.notified();
    let mut updates = api.updates_at(offset);
    if updates.is_empty() {
        let _ = tokio::time::timeout(Duration::from_millis(100), notified).await;
        updates = api.updates_at(offset);
    }
    (StatusCode::OK, Json(json!({"ok": true, "result": updates})))
}

async fn send_message(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    fixture
        .telegram
        .send_attempts
        .fetch_add(1, Ordering::SeqCst);
    let fail = {
        let counter = &fixture.telegram.fail_sends_left;
        let mut left = counter.load(Ordering::SeqCst);
        loop {
            let Some(next) = left.checked_sub(1) else {
                break false;
            };
            match counter.compare_exchange_weak(left, next, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => break true,
                Err(current) => left = current,
            }
        }
    };
    if fail {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "ok": false,
                "error_code": 429,
                "description": "fixture retry",
                "parameters": {"retry_after": 60}
            })),
        );
    }
    let mut sent = fixture.telegram.sent.lock().unwrap();
    sent.push(body.clone());
    let message_id = sent.len();
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "result": {
                "message_id": message_id,
                "chat": {"id": body["chat_id"]},
                "text": body["text"]
            }
        })),
    )
}

async fn completions(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    fixture
        .telegram
        .provider_requests
        .lock()
        .unwrap()
        .push(body);
    let chunk = json!({
        "id": "telegram-pairing-fixture",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "Fixture answer."}, "finish_reason": "stop"}]
    });
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
}

async fn start_fixture(api: TelegramApi) -> (String, tokio::task::JoinHandle<()>) {
    let mut router: Router<FixtureState> = Router::new();
    for token in [BOT_TOKEN, ROTATED_TOKEN] {
        router = router
            .route(&format!("/bot{token}/getMe"), any(get_me))
            .route(
                &format!("/bot{token}/getUpdates"),
                axum::routing::get(get_updates).post(get_updates_json),
            )
            .route(&format!("/bot{token}/sendMessage"), post(send_message));
    }
    router = router.merge(crate::support::responses_mock::routes(post(completions)));
    let router = router.with_state(FixtureState { telegram: api });
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock Telegram and model APIs");
    let address: SocketAddr = listener.local_addr().expect("fixture address");
    let task = tokio::spawn(async move {
        axum::serve(listener, router)
            .await
            .expect("serve fixture APIs");
    });
    (format!("http://{address}"), task)
}

async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve local server port");
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

async fn write_process_config(home: &Path, port: u16, api_base: &str) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.profiles = vec![ProviderProfile {
        id: "telegram-pairing-e2e-provider".to_owned(),
        name: "Telegram Pairing E2E Provider".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{api_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "telegram-pairing-e2e-provider".to_owned(),
        model: "fixture-model".to_owned(),
    });
    let mut value = serde_json::to_value(config).expect("serialize config");
    value["telegram"] = json!({
        "enabled": false,
        "allowed_user_ids": [],
        "allowed_group_ids": [],
        "api_base_url": api_base
    });
    let config: AppConfig = serde_json::from_value(value).expect("decode config");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");

    let mut credentials = CredentialsConfig {
        api_secret: Some(API_SECRET.to_owned()),
        ..CredentialsConfig::default()
    };
    credentials.profiles.insert(
        "telegram-pairing-e2e-provider".to_owned(),
        ProfileSecrets {
            api_key: Some("provider-fixture-key".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    let mut value = serde_json::to_value(credentials).expect("serialize credentials");
    value["telegram_bot_token"] = json!(BOT_TOKEN);
    let credentials: CredentialsConfig = serde_json::from_value(value).expect("decode credentials");
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
}

async fn pairing_post(api: &support::signed::Signed) -> (StatusCode, Value) {
    api.call(reqwest::Method::POST, "/api/telegram/pairing", None)
        .await
}

async fn wait_pairing(api: &support::signed::Signed, state: &str) -> Value {
    support::server::wait_until("Telegram pairing state", || async {
        let status = api.get("/api/telegram/pairing").await;
        (status["state"] == state).then_some(status)
    })
    .await
}

async fn wait_gateway(api: &support::signed::Signed, state: &str) -> Value {
    support::server::wait_until("Telegram gateway connection", || async {
        let status = api.get("/api/telegram/status").await;
        (status["state"] == state).then_some(status)
    })
    .await
}

async fn wait_offset(api: &TelegramApi, minimum: i64) {
    support::server::wait_until("Telegram update cursor", || async {
        api.offsets()
            .last()
            .copied()
            .flatten()
            .filter(|offset| *offset >= minimum)
    })
    .await;
}

async fn wait_sent(api: &TelegramApi, count: usize) -> Vec<Value> {
    support::server::wait_until("Telegram pairing confirmation or reply", || async {
        let sent = api.sent();
        (sent.len() >= count).then_some(sent)
    })
    .await
}

async fn wait_provider_count(api: &TelegramApi, count: usize) -> Vec<Value> {
    support::server::wait_until("model provider request", || async {
        let requests = api.provider_requests();
        (requests.len() >= count).then_some(requests)
    })
    .await
}

async fn open_db(home: &Path) -> SqlitePool {
    support::server::open_db(home).await
}

async fn force_pending_pairing_expired(pool: &SqlitePool) {
    let changed =
        sqlx::query("UPDATE telegram_pairing_sessions SET expires_at=?1 WHERE state='pending'")
            .bind(EXPIRED_PAIRING_AT)
            .execute(pool)
            .await
            .expect("expire pending pairing code in test database");
    assert_eq!(changed.rows_affected(), 1);
}

async fn assert_no_raw_code_in_database(pool: &SqlitePool, codes: &[&str]) {
    let tables = sqlx::query("SELECT name FROM sqlite_master WHERE type='table'")
        .fetch_all(pool)
        .await
        .expect("list database tables");
    for table_row in tables {
        let table: String = table_row.get(0);
        let quoted_table = table.replace('"', "\"\"");
        let columns = sqlx::query(&format!("PRAGMA table_info(\"{quoted_table}\")"))
            .fetch_all(pool)
            .await
            .expect("inspect database table");
        for column in columns {
            let name: String = column.get("name");
            let quoted_column = name.replace('"', "\"\"");
            let values = sqlx::query(&format!(
                "SELECT CAST(\"{quoted_column}\" AS TEXT) FROM \"{quoted_table}\" WHERE typeof(\"{quoted_column}\")='text'"
            ))
            .fetch_all(pool)
            .await
            .expect("read stored values for code secrecy assertion");
            for row in values {
                let value: String = row.get(0);
                for code in codes {
                    assert!(
                        !value.contains(code),
                        "raw pairing code appeared in {table}.{name}"
                    );
                }
            }
        }
    }
}

async fn assert_no_pairing_conversation(api: &support::signed::Signed, needles: &[&str]) {
    let conversations = api.get("/api/conversations").await;
    for conversation in conversations["items"].as_array().into_iter().flatten() {
        if conversation["source"] != "telegram" {
            continue;
        }
        let id = conversation["id"].as_str().expect("conversation ID");
        let detail = api.get(&format!("/api/conversations/{id}")).await;
        for needle in needles {
            assert!(
                !detail.to_string().contains(needle),
                "pairing control text appeared in a conversation: {needle}"
            );
        }
    }
}

fn code_from_response(response: &Value) -> String {
    let code = response["code"].as_str().expect("pairing response code");
    assert!(
        code.len() >= 32,
        "pairing code should exceed the 128-bit minimum"
    );
    assert!(code
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'));
    let deep_link = response["deep_link"].as_str().expect("Telegram deep link");
    let start_payload = deep_link
        .split_once("?start=")
        .expect("deep link start payload")
        .1;
    assert!(start_payload.contains(code));
    assert!(
        start_payload.len() <= 64,
        "Telegram start payload exceeds its 64-character limit"
    );
    code.to_owned()
}

fn assert_status_does_not_expose_secret(status: &Value, code: &str) {
    assert!(status.get("code").is_none());
    assert!(status.get("code_hash").is_none());
    assert!(!status.to_string().contains(code));
}

fn assert_ten_minute_expiry(response: &Value) {
    let expires_at =
        DateTime::parse_from_rfc3339(response["expires_at"].as_str().expect("expiry timestamp"))
            .expect("RFC3339 expiry")
            .with_timezone(&Utc);
    let remaining = expires_at.signed_duration_since(Utc::now());
    assert!(
        (chrono::Duration::minutes(9)..=chrono::Duration::minutes(11)).contains(&remaining),
        "expected a ten-minute pairing lifetime, got {remaining}"
    );
}

fn update_command(update_id: i64, user_id: i64, code: &str) -> Value {
    private_update(update_id, user_id, &format!("/start rushdino_{code}"))
}

fn latest_user_text(request: &Value) -> Option<&str> {
    request["messages"]
        .as_array()?
        .iter()
        .rev()
        .find(|message| message["role"] == "user")?
        .get("content")?
        .as_str()
}

async fn rotate_token(home: &Path) {
    let path: PathBuf = home.join("credentials.toml");
    let mut credentials = CredentialsConfig::load_from_path(&path).expect("load credentials");
    credentials.telegram_bot_token = Some(ROTATED_TOKEN.to_owned());
    credentials.save_to_path(&path).expect("rotate bot token");
}

/// Writes the retired `security.hmac_auth_enabled = false` an upgraded install may still carry;
/// it no longer turns operator authentication off (ADR 0063).
async fn write_legacy_hmac_off(home: &Path) {
    let path = home.join("config.toml");
    let config = std::fs::read_to_string(&path).expect("read fixture config");
    let config = if config.contains("[security]\n") {
        config.replacen("[security]\n", "[security]\nhmac_auth_enabled = false\n", 1)
    } else {
        format!("{config}\n[security]\nhmac_auth_enabled = false\n")
    };
    std::fs::write(&path, config).expect("write legacy HMAC switch");
}

async fn wait_outbox_attempt(pool: &SqlitePool, update_id: i64) -> String {
    support::server::wait_until("failed Telegram delivery queued for retry", || async {
        let row = sqlx::query(
            "SELECT state, attempts, next_attempt_at FROM telegram_outbox WHERE update_id=? ORDER BY sequence DESC LIMIT 1",
        )
        .bind(update_id)
        .fetch_optional(pool)
        .await
        .expect("read queued Telegram reply")?;
        let state: String = row.get(0);
        let attempts: i64 = row.get(1);
        let next_attempt_at: String = row.get(2);
        (state == "pending" && attempts > 0).then_some(next_attempt_at)
    })
    .await
}

async fn wait_outbox_cancelled(pool: &SqlitePool, update_id: i64) {
    support::server::wait_until("revoked queued Telegram reply cancellation", || async {
        let state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM telegram_outbox WHERE update_id=? ORDER BY sequence DESC LIMIT 1",
        )
        .bind(update_id)
        .fetch_optional(pool)
        .await
        .expect("read revoked Telegram reply")?;
        (state.as_deref() == Some("cancelled")).then_some(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn private_pairing_is_authenticated_one_shot_persistent_and_revocable() {
    let telegram = TelegramApi::new();
    let (fixture_base, fixture_task) = start_fixture(telegram.clone()).await;

    let no_auth_home = tempfile::tempdir().expect("create unauthenticated server home");
    let no_auth_port = free_port().await;
    write_process_config(no_auth_home.path(), no_auth_port, &fixture_base).await;
    write_legacy_hmac_off(no_auth_home.path()).await;
    let no_auth_server =
        support::server::start_server(no_auth_home.path(), no_auth_port, API_SECRET).await;
    let no_auth_post = reqwest::Client::new()
        .post(format!("{}/api/telegram/pairing", no_auth_server.api.base))
        .send()
        .await
        .expect("send pairing request without an operator principal");
    assert_eq!(no_auth_post.status(), StatusCode::UNAUTHORIZED);
    let no_auth_pool = open_db(no_auth_home.path()).await;
    let no_auth_sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM telegram_pairing_sessions")
            .fetch_one(&no_auth_pool)
            .await
            .expect("count pairing sessions without an operator principal");
    assert_eq!(no_auth_sessions, 0);
    no_auth_server.kill().await;

    let home = tempfile::tempdir().expect("create isolated server home");
    let port = free_port().await;
    write_process_config(home.path(), port, &fixture_base).await;
    let server = support::server::start_server(home.path(), port, API_SECRET).await;

    let unauthorized = reqwest::Client::new()
        .post(format!("{}/api/telegram/pairing", server.api.base))
        .send()
        .await
        .expect("send unsigned pairing request");
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let idle = wait_pairing(&server.api, "idle").await;
    assert_eq!(idle["paired_users"], json!([]));

    let (status, first_response) = pairing_post(&server.api).await;
    assert_eq!(status, StatusCode::OK, "pairing POST: {first_response}");
    let first_code = code_from_response(&first_response);
    assert!(first_response.get("code_hash").is_none());
    assert_ten_minute_expiry(&first_response);
    assert_eq!(first_response["bot_username"], "rushdino_fixture_bot");
    assert!(first_response["deep_link"]
        .as_str()
        .unwrap()
        .contains(&first_code));
    let pending = wait_pairing(&server.api, "pending").await;
    assert_eq!(pending["expires_at"], first_response["expires_at"]);
    assert_eq!(pending["bot_username"], "rushdino_fixture_bot");
    assert_status_does_not_expose_secret(&pending, &first_code);
    let enabled_status = wait_gateway(&server.api, "connected").await;
    assert_eq!(enabled_status["enabled"], true);
    let config_after_enable = server.api.get("/api/config").await;
    assert_eq!(
        config_after_enable["telegram"]["allowed_user_ids"],
        json!([])
    );
    assert_eq!(
        config_after_enable["telegram"]["allowed_group_ids"],
        json!([])
    );

    let (replacement_status, replacement_response) = pairing_post(&server.api).await;
    assert_eq!(replacement_status, StatusCode::OK);
    let replaced_code = code_from_response(&replacement_response);
    assert_ne!(
        first_code, replaced_code,
        "new request must replace pending code"
    );

    telegram.push(update_command(100, PAIRED_USER, &first_code));
    wait_offset(&telegram, 101).await;
    let still_pending = wait_pairing(&server.api, "pending").await;
    assert_eq!(still_pending["paired_users"], json!([]));
    assert_status_does_not_expose_secret(&still_pending, &first_code);

    let (cancel_status, cancel_body) = server
        .api
        .call(reqwest::Method::DELETE, "/api/telegram/pairing", None)
        .await;
    assert_eq!(
        cancel_status,
        StatusCode::OK,
        "cancel pairing: {cancel_body}"
    );
    assert_eq!(
        wait_pairing(&server.api, "idle").await["paired_users"],
        json!([])
    );
    telegram.push(update_command(101, PAIRED_USER, &replaced_code));
    wait_offset(&telegram, 102).await;
    assert_eq!(
        wait_pairing(&server.api, "idle").await["paired_users"],
        json!([])
    );

    let (_, expired_response) = pairing_post(&server.api).await;
    let expired_code = code_from_response(&expired_response);
    force_pending_pairing_expired(&open_db(home.path()).await).await;
    let expired = wait_pairing(&server.api, "expired").await;
    assert_eq!(expired["expires_at"], EXPIRED_PAIRING_AT);
    assert_status_does_not_expose_secret(&expired, &expired_code);
    telegram.push(update_command(102, PAIRED_USER, &expired_code));
    wait_offset(&telegram, 103).await;
    assert_eq!(
        wait_pairing(&server.api, "expired").await["paired_users"],
        json!([])
    );

    let (_, manual_user_response) = pairing_post(&server.api).await;
    let manual_user_code = code_from_response(&manual_user_response);
    assert_ne!(manual_user_code, expired_code);
    let config_patch = json!({"telegram": {
        "allowed_user_ids": [MANUAL_USER],
        "allowed_group_ids": [GROUP_CHAT]
    }});
    let (patch_status, patch_body) = server
        .api
        .call(reqwest::Method::PATCH, "/api/config", Some(config_patch))
        .await;
    assert_eq!(
        patch_status,
        StatusCode::OK,
        "configure explicit fixture destinations: {patch_body}"
    );

    telegram.push(private_update(
        103,
        MANUAL_USER,
        &format!("/pair {manual_user_code}"),
    ));
    wait_offset(&telegram, 104).await;
    let manual_user_paired = wait_pairing(&server.api, "paired").await;
    assert_eq!(
        manual_user_paired["paired_users"][0]["user_id"],
        MANUAL_USER
    );
    assert_eq!(
        telegram.provider_requests().len(),
        0,
        "pair control from an allowlisted user cannot call the model"
    );
    let manual_confirmation = wait_sent(&telegram, 1).await;
    assert_eq!(manual_confirmation[0]["chat_id"], MANUAL_USER);
    assert!(!manual_confirmation[0]["text"]
        .as_str()
        .unwrap()
        .contains(&manual_user_code));
    assert_no_pairing_conversation(&server.api, &[&manual_user_code]).await;

    let (_, valid_response) = pairing_post(&server.api).await;
    let valid_code = code_from_response(&valid_response);
    let preserved_config = server.api.get("/api/config").await;
    assert_eq!(
        preserved_config["telegram"]["allowed_user_ids"],
        json!([MANUAL_USER])
    );
    assert_eq!(
        preserved_config["telegram"]["allowed_group_ids"],
        json!([GROUP_CHAT])
    );
    telegram.push(group_update(
        104,
        &format!("/start@rushdino_fixture_bot rushdino_{valid_code}"),
    ));
    telegram.push(mismatched_private_update(
        105,
        PAIRED_USER,
        REPLAY_USER,
        &format!("/start rushdino_{valid_code}"),
    ));
    telegram.push(anonymous_private_update(
        106,
        PAIRED_USER,
        &format!("/start rushdino_{valid_code}"),
    ));
    telegram.push(private_update(107, REPLAY_USER, "UNKNOWN_PRIVATE_MARKER"));
    let claim = update_command(108, PAIRED_USER, &valid_code);
    telegram.push_duplicate(claim);
    wait_offset(&telegram, 109).await;

    let paired = wait_pairing(&server.api, "paired").await;
    assert_eq!(paired["paired_users"].as_array().unwrap().len(), 2);
    assert!(paired["paired_users"]
        .as_array()
        .unwrap()
        .iter()
        .any(|user| {
            user["user_id"] == MANUAL_USER
                && user["display_name"] == format!("Fixture {MANUAL_USER}")
                && user["username"] == format!("fixture_{MANUAL_USER}")
        }));
    assert!(paired["paired_users"]
        .as_array()
        .unwrap()
        .iter()
        .any(|user| {
            user["user_id"] == PAIRED_USER
                && user["display_name"] == format!("Fixture {PAIRED_USER}")
                && user["username"] == format!("fixture_{PAIRED_USER}")
        }));
    assert_eq!(
        telegram.provider_requests().len(),
        0,
        "pair control cannot call the model"
    );
    let confirmation = wait_sent(&telegram, 2).await;
    assert_eq!(
        confirmation.len(),
        2,
        "a duplicate claim must create one confirmation"
    );
    assert_eq!(confirmation[0]["text"], confirmation[1]["text"]);
    assert_eq!(confirmation[1]["chat_id"], PAIRED_USER);
    assert!(!confirmation[1]["text"]
        .as_str()
        .unwrap()
        .contains(&valid_code));
    assert_no_pairing_conversation(
        &server.api,
        &["UNKNOWN_PRIVATE_MARKER", &manual_user_code, &valid_code],
    )
    .await;
    assert!(!telegram.provider_requests().iter().any(|request| {
        request.to_string().contains(&valid_code)
            || latest_user_text(request).is_some_and(|text| text.contains("/pair"))
    }));

    let pool = open_db(home.path()).await;
    assert_no_raw_code_in_database(
        &pool,
        &[
            &first_code,
            &replaced_code,
            &expired_code,
            &manual_user_code,
            &valid_code,
        ],
    )
    .await;
    for code in [
        &first_code,
        &replaced_code,
        &expired_code,
        &manual_user_code,
        &valid_code,
    ] {
        assert!(!paired.to_string().contains(code));
    }
    let expected_hash = hex::encode(sha2::Sha256::digest(valid_code.as_bytes()));
    let hash_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM telegram_pairing_sessions WHERE code_hash=?")
            .bind(expected_hash)
            .fetch_one(&pool)
            .await
            .expect("query stored pairing code hash");
    assert_eq!(
        hash_count, 1,
        "the stored pairing credential must be a digest of the raw code"
    );
    let expected_hash = hex::encode(sha2::Sha256::digest(valid_code.as_bytes()));
    assert!(!paired.to_string().contains(&expected_hash));

    let server_port = port;
    server.kill().await;
    let server = support::server::start_server(home.path(), server_port, API_SECRET).await;
    wait_gateway(&server.api, "connected").await;
    let restored = wait_pairing(&server.api, "paired").await;
    assert_eq!(restored["paired_users"], paired["paired_users"]);
    telegram.push(update_command(109, REPLAY_USER, &valid_code));
    wait_offset(&telegram, 110).await;
    assert_eq!(
        wait_pairing(&server.api, "paired").await["paired_users"],
        paired["paired_users"]
    );
    assert_eq!(
        telegram.sent().len(),
        2,
        "replay after restart cannot confirm twice"
    );
    assert_eq!(telegram.provider_requests().len(), 0);

    telegram.push(private_update(110, PAIRED_USER, "PAIRED_CHAT_MARKER"));
    let model_requests = wait_provider_count(&telegram, 1).await;
    assert!(latest_user_text(&model_requests[0])
        .is_some_and(|text| text.contains("PAIRED_CHAT_MARKER")));
    let sent = wait_sent(&telegram, 3).await;
    assert_eq!(sent[2]["chat_id"], PAIRED_USER);
    assert_eq!(sent[2]["text"], "Fixture answer.");
    let conversations = server.api.get("/api/conversations").await;
    let telegram_conversation = conversations["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|conversation| conversation["source"] == "telegram")
        .expect("paired private conversation");
    let detail = server
        .api
        .get(&format!(
            "/api/conversations/{}",
            telegram_conversation["id"].as_str().unwrap()
        ))
        .await;
    assert!(detail["messages"]
        .to_string()
        .contains("PAIRED_CHAT_MARKER"));
    assert!(detail["messages"].to_string().contains("Fixture answer."));

    telegram.fail_next_send();
    telegram.push(private_update(
        111,
        PAIRED_USER,
        "QUEUED_BEFORE_REVOKE_MARKER",
    ));
    let requests = wait_provider_count(&telegram, 2).await;
    assert!(latest_user_text(&requests[1])
        .is_some_and(|text| text.contains("QUEUED_BEFORE_REVOKE_MARKER")));
    let _next_attempt = wait_outbox_attempt(&pool, 111).await;
    let (revoke_status, revoke_body) = server
        .api
        .call(
            reqwest::Method::DELETE,
            &format!("/api/telegram/pairing/users/{PAIRED_USER}"),
            None,
        )
        .await;
    assert_eq!(
        revoke_status,
        StatusCode::OK,
        "revoke paired user: {revoke_body}"
    );
    sqlx::query(
        "UPDATE telegram_outbox SET next_attempt_at=? WHERE update_id=111 AND state='pending'",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(&pool)
    .await
    .expect("make queued item due after revocation");
    wait_outbox_cancelled(&pool, 111).await;
    assert_eq!(
        telegram.sent().len(),
        3,
        "a revoked queued reply cannot be delivered"
    );
    telegram.push(private_update(112, PAIRED_USER, "REVOKED_PRIVATE_MARKER"));
    wait_offset(&telegram, 113).await;
    assert_eq!(
        telegram.provider_requests().len(),
        2,
        "revoked users cannot start new model runs"
    );
    assert_eq!(telegram.sent().len(), 3);

    let (_, token_rotation_code_response) = pairing_post(&server.api).await;
    let token_rotation_code = code_from_response(&token_rotation_code_response);
    telegram.push(update_command(
        113,
        SECOND_PAIRED_USER,
        &token_rotation_code,
    ));
    wait_offset(&telegram, 114).await;
    let second_paired = wait_pairing(&server.api, "paired").await;
    assert!(second_paired["paired_users"]
        .as_array()
        .unwrap()
        .iter()
        .any(|user| user["user_id"] == SECOND_PAIRED_USER));
    let (_, pending_before_token_rotation) = pairing_post(&server.api).await;
    let pending_token_code = code_from_response(&pending_before_token_rotation);
    rotate_token(home.path()).await;
    wait_gateway(&server.api, "connected").await;
    let after_token_rotation = wait_pairing(&server.api, "idle").await;
    assert_eq!(after_token_rotation["paired_users"], json!([]));
    assert!(!after_token_rotation
        .to_string()
        .contains(&pending_token_code));
    telegram.push(update_command(114, REPLAY_USER, &pending_token_code));
    wait_offset(&telegram, 115).await;
    assert_eq!(
        wait_pairing(&server.api, "idle").await["paired_users"],
        json!([])
    );

    let (_, second_valid_response) = pairing_post(&server.api).await;
    let second_valid_code = code_from_response(&second_valid_response);
    telegram.push(update_command(115, SECOND_PAIRED_USER, &second_valid_code));
    wait_offset(&telegram, 116).await;
    let second_pairing = wait_pairing(&server.api, "paired").await;
    assert_eq!(
        second_pairing["paired_users"][0]["user_id"],
        SECOND_PAIRED_USER
    );
    let (_, pending_before_base_rotation) = pairing_post(&server.api).await;
    let pending_base_code = code_from_response(&pending_before_base_rotation);
    let (rotated_base, rotated_fixture_task) = start_fixture(telegram.clone()).await;
    let (base_status, base_response) = server
        .api
        .call(
            reqwest::Method::PATCH,
            "/api/config",
            Some(json!({"telegram": {"api_base_url": rotated_base}})),
        )
        .await;
    assert_eq!(
        base_status,
        StatusCode::OK,
        "rotate Telegram API base: {base_response}"
    );
    wait_gateway(&server.api, "connected").await;
    let after_base_rotation = wait_pairing(&server.api, "idle").await;
    assert_eq!(after_base_rotation["paired_users"], json!([]));
    assert!(!after_base_rotation.to_string().contains(&pending_base_code));
    assert_status_does_not_expose_secret(&after_base_rotation, &pending_base_code);
    telegram.push(update_command(116, REPLAY_USER, &pending_base_code));
    wait_offset(&telegram, 117).await;
    assert_eq!(
        wait_pairing(&server.api, "idle").await["paired_users"],
        json!([])
    );

    let stored_codes = [
        &first_code,
        &replaced_code,
        &expired_code,
        &manual_user_code,
        &valid_code,
        &token_rotation_code,
        &pending_token_code,
        &second_valid_code,
        &pending_base_code,
    ];
    let code_refs = stored_codes
        .iter()
        .map(|code| code.as_str())
        .collect::<Vec<_>>();
    assert_no_raw_code_in_database(&pool, &code_refs).await;
    assert_no_pairing_conversation(&server.api, &code_refs).await;
    assert!(!telegram.provider_requests().iter().any(|request| {
        code_refs
            .iter()
            .any(|code| request.to_string().contains(code))
    }));
    assert!(!after_base_rotation.to_string().contains(BOT_TOKEN));
    assert!(!after_base_rotation.to_string().contains(ROTATED_TOKEN));

    support::server::write_artifact(
        "telegram_pairing.json",
        &json!({
            "test": "private_pairing_is_authenticated_one_shot_persistent_and_revocable",
            "authenticated_pairing_without_initial_destinations": true,
            "unsigned_pairing_rejected": unauthorized.status() == StatusCode::UNAUTHORIZED,
            "hmac_disabled_without_operator_rejected": no_auth_post.status() == StatusCode::UNAUTHORIZED,
            "code_chars": valid_code.len(),
            "expiry_minutes": 10,
            "replacement_cancel_expiry": true,
            "group_pair_redemption_rejected": true,
            "claim_user_id": PAIRED_USER,
            "duplicate_and_restart_confirmation_count": 2,
            "paired_chat_provider_requests": telegram.provider_requests().len(),
            "queued_revoke_state": "cancelled",
            "token_rotation_cleared_user_and_code": true,
            "api_base_rotation_cleared_user_and_code": true,
            "raw_codes_persisted": false
        }),
    );

    server.kill().await;
    fixture_task.abort();
    rotated_fixture_task.abort();
}
