//! Telegram gateway behavior through the production server process and real HTTP boundaries.
//! Writes a repeatable observation record to `$CARGO_TARGET_TMPDIR/telegram_gateway.json`.
//!
//! Failure modes this guards:
//! - private messages from users outside the allowlist, group messages, or mismatched sender/chat IDs reach the agent;
//! - Telegram update replay creates a second run, transcript message, or reply;
//! - a Telegram reply is sent to the wrong chat or Telegram input mutates the desktop transcript;
//! - the gateway leaves a private chat unlinked, so it cannot search desktop history (the search
//!   itself runs as Main in a linked chat in `caller_tokens`), or desktop cannot search that chat;
//! - the bot token appears in an API response;
//! - a rejected send is lost instead of retried, or disabling/re-enabling the gateway loses pending updates;
//! - user-input notices are disconnected from the correct Telegram chat;
//! - a server restart loses the acknowledged update offset and replays completed work.

use crate::support;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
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
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::Notify};

const BOT_TOKEN: &str = "123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890";
const API_SECRET: &str = "telegram-gateway-e2e-api-secret";
const AUTHORIZED_USER: i64 = 118_004_271;
const TELEGRAM_MARKER: &str = "TELEGRAM_SEED_MARKER";
const DESKTOP_MARKER: &str = "DESKTOP_SEED_MARKER";

#[derive(Clone)]
struct TelegramApi {
    updates: Arc<Mutex<Vec<Value>>>,
    offsets: Arc<Mutex<Vec<Option<i64>>>>,
    send_attempts: Arc<AtomicUsize>,
    failed_sends: Arc<AtomicUsize>,
    failed_sends_left: Arc<AtomicUsize>,
    poll_attempts: Arc<AtomicUsize>,
    failed_polls: Arc<AtomicUsize>,
    fail_polls_left: Arc<AtomicUsize>,
    block_next_send: Arc<std::sync::atomic::AtomicBool>,
    lost_ack_mode: Arc<AtomicUsize>,
    accepted: Arc<Notify>,
    release_ack: Arc<Notify>,
    hold_all_sends: Arc<std::sync::atomic::AtomicBool>,
    send_started: Arc<Notify>,
    release_send: Arc<Notify>,
    send_events: tokio::sync::broadcast::Sender<usize>,
    sent: Arc<Mutex<Vec<Value>>>,
    notify: Arc<Notify>,
}

impl TelegramApi {
    fn new(updates: Vec<Value>, failed_sends: usize) -> Self {
        let (send_events, _) = tokio::sync::broadcast::channel(32);
        Self {
            updates: Arc::new(Mutex::new(updates)),
            offsets: Arc::default(),
            send_attempts: Arc::new(AtomicUsize::new(0)),
            failed_sends: Arc::default(),
            failed_sends_left: Arc::new(AtomicUsize::new(failed_sends)),
            poll_attempts: Arc::default(),
            failed_polls: Arc::default(),
            fail_polls_left: Arc::new(AtomicUsize::new(1)),
            block_next_send: Arc::default(),
            lost_ack_mode: Arc::default(),
            accepted: Arc::new(Notify::new()),
            release_ack: Arc::new(Notify::new()),
            hold_all_sends: Arc::default(),
            send_started: Arc::new(Notify::new()),
            release_send: Arc::new(Notify::new()),
            send_events,
            sent: Arc::default(),
            notify: Arc::new(Notify::new()),
        }
    }

    fn push_update(&self, update: Value) {
        self.updates.lock().unwrap().push(update);
        self.notify.notify_one();
    }

    fn push_update_without_waking_poll(&self, update: Value) {
        self.updates.lock().unwrap().push(update);
    }

    fn batch_at(&self, offset: Option<i64>) -> Vec<Value> {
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

    fn sent_messages(&self) -> Vec<Value> {
        self.sent.lock().unwrap().clone()
    }

    fn offsets(&self) -> Vec<Option<i64>> {
        self.offsets.lock().unwrap().clone()
    }

    fn fail_next_sends(&self, count: usize) {
        self.failed_sends_left.store(count, Ordering::SeqCst);
    }
}

#[derive(Clone, Default)]
struct ProviderApi {
    requests: Arc<Mutex<Vec<Value>>>,
    progress_ready: Arc<Notify>,
    progress_release: Arc<Notify>,
    async_task_command: Arc<Mutex<Option<String>>>,
}

impl ProviderApi {
    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

#[derive(Clone)]
struct FixtureState {
    telegram: TelegramApi,
    provider: ProviderApi,
}

fn telegram_update(
    update_id: i64,
    chat_id: i64,
    sender_id: i64,
    chat_type: &str,
    text: &str,
) -> Value {
    json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id * 10,
            "chat": {"id": chat_id, "type": chat_type},
            "from": {"id": sender_id, "is_bot": false, "first_name": "Fixture"},
            "date": 1_790_000_000,
            "text": text
        }
    })
}

async fn telegram_get_me() -> Json<Value> {
    Json(json!({
        "ok": true,
        "result": {
            "id": 123_456_789,
            "is_bot": true,
            "first_name": "RushDino Fixture",
            "username": "rushdino_fixture_bot"
        }
    }))
}

async fn telegram_get_updates(
    State(fixture): State<FixtureState>,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    telegram_updates_response(
        &fixture.telegram,
        query.get("offset").and_then(|value| value.parse().ok()),
    )
    .await
}

async fn telegram_get_updates_json(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    telegram_updates_response(&fixture.telegram, body["offset"].as_i64()).await
}

async fn telegram_updates_response(api: &TelegramApi, offset: Option<i64>) -> impl IntoResponse {
    api.poll_attempts.fetch_add(1, Ordering::SeqCst);
    let should_fail = {
        let counter = &api.fail_polls_left;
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
    if should_fail {
        api.failed_polls.fetch_add(1, Ordering::SeqCst);
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "ok": false,
                "error_code": 429,
                "description": "fixture poll rate limit",
                "parameters": {"retry_after": 1}
            })),
        );
    }
    api.offsets.lock().unwrap().push(offset);
    let notified = api.notify.notified();
    let mut updates = api.batch_at(offset);
    if updates.is_empty() {
        // Model a bounded long poll so the worker does not busy-loop in this local fixture.
        let _ = tokio::time::timeout(Duration::from_millis(100), notified).await;
        updates = api.batch_at(offset);
    }
    (StatusCode::OK, Json(json!({"ok": true, "result": updates})))
}

async fn telegram_send_message(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let api = &fixture.telegram;
    let attempt = api.send_attempts.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = api.send_events.send(attempt);
    if api.block_next_send.swap(false, Ordering::SeqCst) {
        api.send_started.notify_one();
        api.release_send.notified().await;
    }
    let forced_failure = api.hold_all_sends.load(Ordering::SeqCst);
    let rate_limit = {
        let counter = &api.failed_sends_left;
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
    if forced_failure || rate_limit {
        api.failed_sends.fetch_add(1, Ordering::SeqCst);
        return (
            if rate_limit {
                StatusCode::TOO_MANY_REQUESTS
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            },
            Json(json!({
                "ok": false,
                "error_code": if rate_limit { 429 } else { 503 },
                "description": "fixture send failure",
                "parameters": if rate_limit { json!({"retry_after": 0}) } else { Value::Null }
            })),
        )
            .into_response();
    }
    api.sent.lock().unwrap().push(body.clone());
    match api.lost_ack_mode.swap(0, Ordering::SeqCst) {
        1 => return (StatusCode::OK, "{").into_response(),
        2 => {
            api.accepted.notify_one();
            api.release_ack.notified().await;
        }
        _ => {}
    }
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "result": {
                "message_id": api.sent.lock().unwrap().len(),
                "chat": {"id": body["chat_id"]},
                "text": body["text"]
            }
        })),
    )
        .into_response()
}

fn message_text(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

async fn recorded_completions(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    fixture.provider.requests.lock().unwrap().push(body.clone());
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let latest_user_index = messages
        .iter()
        .rposition(|message| message["role"] == "user");
    let latest_user_text = latest_user_index
        .map(|index| message_text(&messages[index]))
        .unwrap_or_default();
    let query = if latest_user_text.contains("RECALL_DESKTOP_SEED_MARKER") {
        Some((DESKTOP_MARKER, "desktop"))
    } else if latest_user_text.contains("RECALL_TELEGRAM_SEED_MARKER") {
        Some((TELEGRAM_MARKER, "telegram"))
    } else {
        None
    };
    let tool_outputs: Vec<_> = messages[latest_user_index.unwrap_or(0)..]
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str())
        .collect();
    let input_submitted = tool_outputs.iter().any(|output| {
        serde_json::from_str::<Value>(output)
            .ok()
            .is_some_and(|result| result["status"] == "submitted")
    });
    let chunk = if latest_user_text == "LOST_ACK_LONG" {
        json!({"choices":[{"index":0,"delta":{"content":format!("LONG_CHUNK_START_{}", "x".repeat(5000))},"finish_reason":"stop"}]})
    } else if latest_user_text == "ASYNC_TASK_CREATE_MARKER" && tool_outputs.is_empty() {
        let command = fixture
            .provider
            .async_task_command
            .lock()
            .unwrap()
            .clone()
            .expect("Task fixture command");
        tool_call("bash", json!({"command":command,"timeoutSeconds":30}))
    } else if latest_user_text.starts_with("PROACTIVE_") {
        let notified = tool_outputs.iter().any(|output| {
            serde_json::from_str::<Value>(output)
                .ok()
                .is_some_and(|value| value["message_id"].is_string())
        });
        if !notified {
            tool_call(
                "send_message",
                json!({"text":"Checked the first milestone; waiting for the last result."}),
            )
        } else {
            fixture.provider.progress_ready.notify_one();
            fixture.provider.progress_release.notified().await;
            let text = if latest_user_text == "PROACTIVE_REPEAT_MARKER" {
                "Checked the first milestone; waiting for the last result."
            } else {
                "Final distinct result."
            };
            json!({"choices":[{"index":0,"delta":{"content":text},"finish_reason":"stop"}]})
        }
    } else if latest_user_text.contains("ASK_OPERATOR_INPUT_MARKER") && !input_submitted {
        tool_call(
            "request_user_input",
            json!({
                "kind": "question",
                "prompt": "OPERATOR_INPUT_QUESTION_MARKER",
                "type": "text",
                "required": true
            }),
        )
    } else if latest_user_text.contains("ASK_OPERATOR_INPUT_MARKER") {
        json!({
            "id": "telegram-e2e-input-resumed",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "Input received: fixture-input-answer."}, "finish_reason": "stop"}]
        })
    } else if query.is_some() {
        json!({
            "id": "telegram-e2e-final",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "Recall completed."}, "finish_reason": "stop"}]
        })
    } else {
        json!({
            "id": "telegram-e2e-answer",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "Fixture answer."}, "finish_reason": "stop"}]
        })
    };
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
}

fn tool_call(name: &str, arguments: Value) -> Value {
    json!({
        "id": "telegram-e2e-tool-call",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call-{}", uuid::Uuid::new_v4().simple()),
            "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()}
        }]}, "finish_reason": "tool_calls"}]
    })
}

async fn start_fixture_servers(
    telegram: TelegramApi,
    provider: ProviderApi,
) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route(&format!("/bot{BOT_TOKEN}/getMe"), any(telegram_get_me))
        .route(
            &format!("/bot{BOT_TOKEN}/getUpdates"),
            axum::routing::get(telegram_get_updates).post(telegram_get_updates_json),
        )
        .route(
            &format!("/bot{BOT_TOKEN}/sendMessage"),
            post(telegram_send_message),
        )
        .route("/bot987654321:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890/getMe", any(|| async {
            Json(json!({"ok":true,"result":{"id":987654321,"is_bot":true,"first_name":"Replacement fixture","username":"replacement_fixture_bot"}}))
        }))
        .route("/bot987654321:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890/getUpdates", any(|| async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            Json(json!({"ok":true,"result":[]}))
        }))
        .route("/bot987654321:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890/sendMessage", post(telegram_send_message))
        .merge(support::responses_mock::routes(post(recorded_completions)))
        .with_state(FixtureState { telegram, provider });
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake Telegram and provider APIs");
    let addr: SocketAddr = listener.local_addr().expect("fixture address");
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("serve fixture APIs");
    });
    (format!("http://{addr}"), server)
}

async fn write_process_config(home: &Path, port: u16, api_base: &str) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize fixture home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.agent.thinking_level = Some("high".to_owned());
    config.db_path = home.join("data.db");
    config.profiles = vec![ProviderProfile {
        id: "telegram-e2e-provider".to_owned(),
        name: "Telegram E2E Provider".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{api_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "telegram-e2e-provider".to_owned(),
        model: "fixture-model".to_owned(),
    });
    let mut config_value = serde_json::to_value(config).expect("serialize app config");
    config_value["telegram"] = json!({
        "enabled": false,
        "allowed_user_ids": [AUTHORIZED_USER],
        "api_base_url": api_base
    });
    let config: AppConfig = serde_json::from_value(config_value).expect("decode Telegram config");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save test config");

    let mut credentials = CredentialsConfig {
        api_secret: Some(API_SECRET.to_owned()),
        ..CredentialsConfig::default()
    };
    credentials.profiles.insert(
        "telegram-e2e-provider".to_owned(),
        ProfileSecrets {
            api_key: Some("provider-fixture-key".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    let mut credential_value =
        serde_json::to_value(credentials).expect("serialize fixture credentials");
    credential_value["telegram_bot_token"] = json!(BOT_TOKEN);
    let credentials: CredentialsConfig =
        serde_json::from_value(credential_value).expect("decode Telegram credentials");
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save test credentials");
}

async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("reserve local server port");
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

async fn wait_for_telegram_conversation(api: &support::signed::Signed) -> (String, Value) {
    support::server::wait_until("Telegram inbound message and reply", || async {
        let conversations = api.get("/api/conversations").await;
        let telegram: Vec<_> = conversations["items"]
            .as_array()?
            .iter()
            .filter(|conversation| conversation["source"] == "telegram")
            .collect();
        if telegram.len() != 1 {
            return None;
        }
        let id = telegram[0]["id"].as_str()?.to_owned();
        let detail = api.get(&format!("/api/conversations/{id}")).await;
        let messages = detail["messages"].as_array()?;
        (messages.len() >= 2).then_some((id, detail))
    })
    .await
}

/// `rushdino session search` as Main in the desktop conversation: what the operator's own call
/// runs as (ADR 0045), the same scope Main's desktop shell gets. The linked Telegram chat's own
/// search runs with a caller token issued in-process, in `caller_tokens`.
async fn desktop_history(api: &support::signed::Signed, query: &str) -> Value {
    let (status, result) = api
        .call(
            reqwest::Method::POST,
            "/api/agent-tools/history",
            Some(json!({"args": {"action": "search", "query": query, "limit": 30}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    result
}

async fn wait_for_input_request(api: &support::signed::Signed, conversation_id: &str) -> Value {
    support::server::wait_until(
        "Telegram request_user_input pending in conversation",
        || async {
            let detail = api
                .get(&format!("/api/conversations/{conversation_id}"))
                .await;
            detail["pendingInputRequests"]
                .as_array()?
                .iter()
                .find(|request| {
                    request["payload"]["spec"]["title"] == "OPERATOR_INPUT_QUESTION_MARKER"
                })
                .cloned()
        },
    )
    .await
}

async fn wait_for_status(api: &support::signed::Signed, state: &str) -> Value {
    support::server::wait_until("Telegram gateway status", || async {
        let status = api.get("/api/telegram/status").await;
        (status["state"] == state).then_some(status)
    })
    .await
}

async fn patch_config(api: &support::signed::Signed, patch: Value) -> Value {
    let (status, response) = api
        .call(reqwest::Method::PATCH, "/api/config", Some(patch))
        .await;
    assert_eq!(status, StatusCode::OK, "PATCH /api/config: {response}");
    response
}

async fn wait_for_sent_count(telegram: &TelegramApi, count: usize) -> Vec<Value> {
    support::server::wait_until("Telegram sendMessage delivery", || async {
        let sent = telegram.sent_messages();
        (sent.len() >= count).then_some(sent)
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn telegram_gateway_filters_deduplicates_replies_recalls_and_recovers() {
    let telegram = TelegramApi::new(
        vec![
            telegram_update(
                1,
                700_222,
                700_222,
                "private",
                "UNAUTHORIZED_PRIVATE_MARKER",
            ),
            telegram_update(2, -88_111, AUTHORIZED_USER, "group", "GROUP_MESSAGE_MARKER"),
            telegram_update(
                3,
                AUTHORIZED_USER,
                700_222,
                "private",
                "MISMATCHED_PRIVATE_MARKER",
            ),
            telegram_update(
                4,
                AUTHORIZED_USER,
                AUTHORIZED_USER,
                "private",
                TELEGRAM_MARKER,
            ),
            telegram_update(
                4,
                AUTHORIZED_USER,
                AUTHORIZED_USER,
                "private",
                TELEGRAM_MARKER,
            ),
        ],
        1,
    );
    let provider = ProviderApi::default();
    let (fixture_base, fixture_server) =
        start_fixture_servers(telegram.clone(), provider.clone()).await;
    let home = tempfile::tempdir().expect("create server home");
    let port = free_port().await;
    write_process_config(home.path(), port, &fixture_base).await;

    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    let status = wait_for_status(&server.api, "disabled").await;
    assert_eq!(status["enabled"], false);
    assert_eq!(status["bot_username"], Value::Null);

    let credential_response = server.api.get("/api/credentials").await;
    assert_eq!(credential_response["telegram_bot_token"], "***");
    let credential_json = credential_response.to_string();
    assert!(!credential_json.contains(BOT_TOKEN));
    assert!(!status.to_string().contains(BOT_TOKEN));

    patch_config(&server.api, json!({"telegram": {"enabled": true}})).await;
    let connected = wait_for_status(&server.api, "connected").await;
    assert_eq!(connected["enabled"], true);
    assert_eq!(connected["bot_username"], "rushdino_fixture_bot");

    let desktop_before_telegram = server.api.get("/api/conversations/desktop").await;
    assert_eq!(
        desktop_before_telegram["messages"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let (telegram_conversation_id, telegram_detail) =
        wait_for_telegram_conversation(&server.api).await;
    assert_eq!(
        telegram_detail["messages"].as_array().unwrap().len(),
        2,
        "the duplicated update must persist one user turn and one reply"
    );
    let telegram_messages = telegram_detail["messages"].as_array().unwrap();
    assert!(telegram_messages.iter().any(|message| {
        message["role"] == "user" && message["content"].as_str() == Some(TELEGRAM_MARKER)
    }));
    assert!(!telegram_detail
        .to_string()
        .contains("UNAUTHORIZED_PRIVATE_MARKER"));
    assert!(!telegram_detail.to_string().contains("GROUP_MESSAGE_MARKER"));
    assert!(!telegram_detail
        .to_string()
        .contains("MISMATCHED_PRIVATE_MARKER"));
    assert_eq!(
        provider.requests().len(),
        1,
        "one accepted update should run once"
    );

    let sent = wait_for_sent_count(&telegram, 1).await;
    assert_eq!(sent.len(), 1, "one logical reply should be delivered");
    assert!(
        telegram.send_attempts.load(Ordering::SeqCst) >= 2,
        "the first rate-limited send should be retried"
    );
    assert_eq!(
        telegram.failed_sends.load(Ordering::SeqCst),
        1,
        "the fixture must observe the initial rate-limited attempt"
    );
    assert_eq!(telegram.failed_polls.load(Ordering::SeqCst), 1);
    assert!(telegram.poll_attempts.load(Ordering::SeqCst) >= 2);
    assert_eq!(sent[0]["chat_id"], AUTHORIZED_USER);
    assert_eq!(sent[0]["text"], "Fixture answer.");
    let desktop_after_telegram = server.api.get("/api/conversations/desktop").await;
    assert_eq!(
        desktop_after_telegram["messages"], desktop_before_telegram["messages"],
        "Telegram input must remain in its own transcript"
    );

    server.api.turn("desktop", DESKTOP_MARKER).await;
    let requests_after_seed = provider.requests();
    let telegram_request = &requests_after_seed[0];
    let desktop_request = requests_after_seed
        .iter()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["role"] == "user" && message_text(message).contains(DESKTOP_MARKER)
                })
            })
        })
        .expect("find Main provider request");
    assert_eq!(telegram_request["model"], "gpt-6.1-terra");
    assert_eq!(desktop_request["model"], telegram_request["model"]);
    assert_eq!(telegram_request["reasoning_effort"], "high");
    assert_eq!(
        desktop_request["reasoning_effort"],
        telegram_request["reasoning_effort"]
    );
    assert!(
        !desktop_request["messages"]
            .to_string()
            .contains(TELEGRAM_MARKER),
        "Main's provider request must not contain Telegram conversation history"
    );
    let desktop_after_seed = server.api.get("/api/conversations/desktop").await;
    assert!(desktop_after_seed["messages"]
        .to_string()
        .contains(DESKTOP_MARKER));

    telegram.push_update(telegram_update(
        5,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "RECALL_DESKTOP_SEED_MARKER",
    ));
    let _ = wait_for_sent_count(&telegram, 2).await;
    let recall_request = provider
        .requests()
        .into_iter()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["role"] == "user"
                        && message_text(message).contains("RECALL_DESKTOP_SEED_MARKER")
                })
            })
        })
        .expect("find Telegram recall provider request");
    assert_eq!(recall_request["model"], "gpt-6.1-terra");
    assert_eq!(recall_request["reasoning_effort"], "high");
    assert!(recall_request["messages"]
        .to_string()
        .contains(TELEGRAM_MARKER));
    assert!(
        !recall_request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "user" && message_text(message) == DESKTOP_MARKER),
        "Telegram's provider request must not contain Main conversation history"
    );
    // A caller token lives only inside the server process, so this child-process test cannot
    // search as Main in the Telegram chat; `caller_tokens` runs that search through the route
    // with a linked chat. Here: the gateway linked the chat, which is what lets it recall desktop.
    let pool = support::server::open_db(home.path()).await;
    let linked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM telegram_chat_bindings WHERE conversation_id=?)",
    )
    .bind(&telegram_conversation_id)
    .fetch_one(&pool)
    .await
    .expect("read chat bindings");
    pool.close().await;
    assert!(linked, "the private chat's conversation is not linked");

    let desktop_before_telegram_recall = server.api.get("/api/conversations/desktop").await;
    assert_eq!(
        desktop_before_telegram_recall["messages"], desktop_after_seed["messages"],
        "Telegram recall must not append to the desktop transcript"
    );
    server
        .api
        .turn("desktop", "RECALL_TELEGRAM_SEED_MARKER")
        .await;
    let desktop_to_telegram = desktop_history(&server.api, TELEGRAM_MARKER).await;
    assert!(desktop_to_telegram["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| {
            item["conversationId"] == telegram_conversation_id
                && item["source"] == "telegram"
                && item["content"]
                    .as_str()
                    .is_some_and(|text| text.contains(TELEGRAM_MARKER))
        }));
    let desktop_after_telegram_recall = server.api.get("/api/conversations/desktop").await;
    assert!(
        !desktop_after_telegram_recall["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| {
                message["role"] == "user" && message["content"].as_str() == Some(TELEGRAM_MARKER)
            }),
        "history recall must not copy the Telegram user turn into desktop"
    );

    telegram.push_update(telegram_update(
        6,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "ASK_OPERATOR_INPUT_MARKER",
    ));
    let input_request = wait_for_input_request(&server.api, &telegram_conversation_id).await;
    assert_eq!(input_request["conversationId"], telegram_conversation_id);
    assert_eq!(
        input_request["payload"]["spec"]["title"],
        "OPERATOR_INPUT_QUESTION_MARKER"
    );
    let sent = wait_for_sent_count(&telegram, 3).await;
    assert_eq!(sent[2]["chat_id"], AUTHORIZED_USER);
    assert!(sent[2]["text"]
        .as_str()
        .is_some_and(|text| text.contains("OPERATOR_INPUT_QUESTION_MARKER")));

    let input_id = input_request["requestId"]
        .as_str()
        .expect("input request id");
    let decisions = server.api.get("/api/input-requests").await;
    assert!(
        decisions["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|request| {
                request["requestId"] == input_id
                    && request["conversationId"] == telegram_conversation_id
                    && request["payload"]["spec"]["title"] == "OPERATOR_INPUT_QUESTION_MARKER"
            }),
        "Telegram input must be available to desktop Decisions polling"
    );
    let (resolve_status, resolved) = server
        .api
        .call(
            reqwest::Method::POST,
            &format!("/api/input-requests/{input_id}"),
            Some(json!({
                "status": "submitted",
                "values": {"answer": "fixture-input-answer"}
            })),
        )
        .await;
    assert_eq!(resolve_status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["requestId"], input_id);
    assert!(!server.api.get("/api/input-requests").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|request| request["requestId"] == input_id));
    let sent = wait_for_sent_count(&telegram, 4).await;
    assert_eq!(sent[3]["chat_id"], AUTHORIZED_USER);
    assert!(sent[3]["text"]
        .as_str()
        .is_some_and(|text| text.contains("fixture-input-answer")));

    patch_config(&server.api, json!({"telegram": {"enabled": false}})).await;
    let disabled = wait_for_status(&server.api, "disabled").await;
    assert_eq!(disabled["enabled"], false);
    telegram.push_update_without_waking_poll(telegram_update(
        7,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "PENDING_WHILE_DISABLED_MARKER",
    ));
    assert_eq!(telegram.sent_messages().len(), 4);

    patch_config(&server.api, json!({"telegram": {"enabled": true}})).await;
    let _ = wait_for_status(&server.api, "connected").await;
    let _ = wait_for_sent_count(&telegram, 5).await;

    let telegram_after_enable = server
        .api
        .get(&format!("/api/conversations/{telegram_conversation_id}"))
        .await;
    let telegram_user_messages: Vec<_> = telegram_after_enable["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .collect();
    assert_eq!(telegram_user_messages.len(), 4);
    for marker in [
        TELEGRAM_MARKER,
        "RECALL_DESKTOP_SEED_MARKER",
        "ASK_OPERATOR_INPUT_MARKER",
        "PENDING_WHILE_DISABLED_MARKER",
    ] {
        assert_eq!(
            telegram_user_messages
                .iter()
                .filter(|message| message["content"].as_str() == Some(marker))
                .count(),
            1,
            "Telegram turn {marker} should be stored exactly once"
        );
    }

    telegram.fail_next_sends(1);
    telegram.block_next_send.store(true, Ordering::SeqCst);
    let send_started = telegram.send_started.notified();
    let mut send_events = telegram.send_events.subscribe();
    telegram.push_update(telegram_update(
        9,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "PAUSE_OUTBOX_MARKER",
    ));
    tokio::time::timeout(Duration::from_secs(10), send_started)
        .await
        .expect("gateway starts the queued Telegram reply send");
    let blocked_send_attempt = tokio::time::timeout(Duration::from_secs(1), send_events.recv())
        .await
        .expect("observe the blocked send attempt")
        .expect("send attempt event remains available");
    assert_eq!(
        blocked_send_attempt,
        telegram.send_attempts.load(Ordering::SeqCst),
        "drain the in-flight attempt before observing paused retries"
    );
    patch_config(&server.api, json!({"telegram": {"enabled": false}})).await;
    let paused = wait_for_status(&server.api, "disabled").await;
    assert_eq!(paused["enabled"], false);
    telegram.hold_all_sends.store(true, Ordering::SeqCst);
    telegram.release_send.notify_one();
    support::server::wait_until("the paused reply is recorded as retryable", || async {
        (telegram.failed_sends.load(Ordering::SeqCst) >= 2).then_some(())
    })
    .await;
    assert_eq!(telegram.sent_messages().len(), 5);
    let unexpected_send_while_disabled =
        tokio::time::timeout(Duration::from_secs(2), send_events.recv()).await;
    let outbox_paused_while_disabled = unexpected_send_while_disabled.is_err();
    assert!(
        outbox_paused_while_disabled,
        "outbox retry must pause while Telegram is disabled"
    );
    telegram.hold_all_sends.store(false, Ordering::SeqCst);
    patch_config(&server.api, json!({"telegram": {"enabled": true}})).await;
    let _ = wait_for_status(&server.api, "connected").await;
    let sent_after_resume = wait_for_sent_count(&telegram, 6).await;
    assert_eq!(sent_after_resume[5]["chat_id"], AUTHORIZED_USER);
    assert_eq!(sent_after_resume[5]["text"], "Fixture answer.");
    let final_telegram_detail = server
        .api
        .get(&format!("/api/conversations/{telegram_conversation_id}"))
        .await;
    let final_telegram_users: Vec<_> = final_telegram_detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .collect();
    assert_eq!(final_telegram_users.len(), 5);
    for marker in [
        TELEGRAM_MARKER,
        "RECALL_DESKTOP_SEED_MARKER",
        "ASK_OPERATOR_INPUT_MARKER",
        "PENDING_WHILE_DISABLED_MARKER",
        "PAUSE_OUTBOX_MARKER",
    ] {
        assert_eq!(
            final_telegram_users
                .iter()
                .filter(|message| message["content"].as_str() == Some(marker))
                .count(),
            1,
            "Telegram turn {marker} should be stored exactly once"
        );
    }

    support::server::wait_until(
        "Telegram update offset persisted before restart",
        || async {
            telegram
                .offsets()
                .iter()
                .any(|offset| offset.is_some_and(|offset| offset >= 10))
                .then_some(())
        },
    )
    .await;
    let offsets_before_restart = telegram.offsets();
    let sent_before_restart = telegram.sent_messages().len();
    assert!(
        telegram
            .sent_messages()
            .iter()
            .all(|message| message["chat_id"] == AUTHORIZED_USER),
        "every Telegram reply and operator notice must go to the bound private chat"
    );
    let provider_requests_before_restart = provider.requests().len();
    let requests_before_restart = offsets_before_restart.len();
    let messages_before_restart = final_telegram_detail["messages"].clone();

    server.kill().await;
    let restarted = support::server::start_server(home.path(), port, API_SECRET).await;
    let restarted_status = wait_for_status(&restarted.api, "connected").await;
    assert_eq!(restarted_status["bot_username"], "rushdino_fixture_bot");
    support::server::wait_until(
        "Telegram poll resumes with the persisted offset",
        || async {
            let offsets = telegram.offsets();
            (offsets.len() > requests_before_restart
                && offsets
                    .iter()
                    .skip(requests_before_restart)
                    .any(|offset| offset.is_some_and(|offset| offset >= 10)))
            .then_some(())
        },
    )
    .await;

    let restarted_detail = restarted
        .api
        .get(&format!("/api/conversations/{telegram_conversation_id}"))
        .await;
    assert_eq!(restarted_detail["messages"], messages_before_restart);
    assert_eq!(telegram.sent_messages().len(), sent_before_restart);
    assert_eq!(provider.requests().len(), provider_requests_before_restart);

    let telemetry_db = support::server::open_db(home.path()).await;
    let result_receipt = support::server::wait_until(
        "Telegram result response reason and final delivery timestamp",
        || async {
            let receipt = sqlx::query_as::<
                _,
                (
                    Option<String>,
                    Option<String>,
                    Option<String>,
                    Option<String>,
                ),
            >(
                "SELECT u.response_reason,u.dispatched_at,u.completed_at,o.sent_at \
                 FROM telegram_updates u JOIN telegram_outbox o \
                   ON o.bot_id=u.bot_id AND o.update_id=u.update_id \
                 WHERE u.bot_id=?1 AND u.update_id=4 AND o.kind='result' \
                 ORDER BY o.chunk_index DESC LIMIT 1",
            )
            .bind(123_456_789_i64)
            .fetch_optional(&telemetry_db)
            .await
            .expect("read Telegram telemetry receipt");
            match receipt {
                Some(receipt) if receipt.3.is_some() => Some(receipt),
                _ => None,
            }
        },
    )
    .await;
    assert_eq!(result_receipt.0.as_deref(), Some("direct"));
    assert!(
        result_receipt.1.is_some(),
        "successful run records dispatch time"
    );
    assert!(
        result_receipt.2.is_some(),
        "successful run records result enqueue time"
    );
    assert!(
        result_receipt.3.is_some(),
        "successful final chunk records send time"
    );
    let connection_events: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT state,error_category,created_at FROM telegram_connection_events \
         WHERE bot_id=?1 ORDER BY id",
    )
    .bind(123_456_789_i64)
    .fetch_all(&telemetry_db)
    .await
    .expect("read connection transition events");
    assert!(connection_events.iter().any(|event| event.0 == "connected"));
    assert!(
        connection_events
            .windows(2)
            .all(|events| events[0].0 != events[1].0),
        "repeated status polling must not create duplicate transition events: {connection_events:?}"
    );
    assert!(
        connection_events
            .windows(2)
            .any(|events| events[0].0 == "connected" && events[1].0 == "error"),
        "the initial Telegram polling failure follows an established connection: {connection_events:?}"
    );
    let channel_metrics = restarted
        .api
        .get("/api/channels/telegram/metrics?range=24h&tzOffsetMinutes=0")
        .await;
    assert!(
        channel_metrics["connection"]["disconnects"]
            .as_i64()
            .is_some_and(|disconnects| disconnects >= 1),
        "API disconnect count includes the observed connected-to-error transition: {channel_metrics}"
    );
    let connection_event_evidence = json!(connection_events);
    assert!(!connection_event_evidence.to_string().contains(BOT_TOKEN));
    assert!(!connection_event_evidence
        .to_string()
        .contains("fingerprint"));

    let telemetry_evidence = json!({
        "acceptedUpdateResponseReason": result_receipt.0,
        "dispatchedAt": result_receipt.1,
        "completedAt": result_receipt.2,
        "finalSentAt": result_receipt.3,
        "connectionEvents": connection_event_evidence,
        "disconnectsReportedByApi": channel_metrics["connection"]["disconnects"]
    });
    let mut artifact = json!({
        "status": {"enabled": connected["enabled"], "state": connected["state"], "botUsername": connected["bot_username"]},
        "acceptedTelegramConversationId": telegram_conversation_id,
        "acceptedTelegramMessages": telegram_messages.len(),
        "telegramReplyChatId": sent[0]["chat_id"],
        "sendAttemptsAfterRateLimit": telegram.send_attempts.load(Ordering::SeqCst),
        "pollRecoveredAfterRateLimit": telegram.failed_polls.load(Ordering::SeqCst) == 1 && telegram.poll_attempts.load(Ordering::SeqCst) >= 2,
        "desktopHistoryUnchangedByTelegram": desktop_after_telegram["messages"] == desktop_before_telegram["messages"],
        "mainAndTelegramModel": telegram_request["model"],
        "mainAndTelegramEffort": telegram_request["reasoning_effort"],
        "providerRequestHistoriesSeparate": true,
        "telegramChatLinked": linked,
        "desktopCanRecallTelegram": desktop_to_telegram["items"].as_array().is_some_and(|items| items.iter().any(|item| item["conversationId"] == telegram_conversation_id && item["source"] == "telegram" && item["content"].as_str().is_some_and(|text| text.contains(TELEGRAM_MARKER)))),
        "desktopTranscriptUnchangedByTelegramRecall": !desktop_after_telegram_recall["messages"].as_array().unwrap().iter().any(|message| message["role"] == "user" && message["content"].as_str() == Some(TELEGRAM_MARKER)),
        "inputRequestNotifiedToTelegramChat": sent[2]["chat_id"] == AUTHORIZED_USER && sent[2]["text"].as_str().is_some_and(|text| text.contains("OPERATOR_INPUT_QUESTION_MARKER")),
        "inputRequestAvailableInDesktopDecisions": true,
        "inputResultResumedToTelegramChat": sent[3]["chat_id"] == AUTHORIZED_USER && sent[3]["text"].as_str().is_some_and(|text| text.contains("fixture-input-answer")),
        "pendingUpdateProcessedAfterReenable": true,
        "outboxPausedWhileDisabled": outbox_paused_while_disabled,
        "outboxResumedAfterReenable": sent_after_resume[5]["chat_id"] == AUTHORIZED_USER,
        "allRepliesAndNoticesWentToBoundChat": telegram.sent_messages().iter().all(|message| message["chat_id"] == AUTHORIZED_USER),
        "restartKeptTelegramMessages": restarted_detail["messages"] == messages_before_restart,
        "restartDidNotRepeatProviderOrReply": provider.requests().len() == provider_requests_before_restart && telegram.sent_messages().len() == sent_before_restart,
        "tokenMasked": credential_response["telegram_bot_token"] == "***"
    });
    artifact["telemetry"] = telemetry_evidence;
    // The running engine still has its provider, but new runs must resolve current credentials.
    let credential_path = home.path().join("credentials.toml");
    let saved_credentials = std::fs::read(&credential_path).expect("read fixture credentials");
    let mut missing_provider =
        CredentialsConfig::load_from_path(&credential_path).expect("load fixture credentials");
    missing_provider.profiles.remove("telegram-e2e-provider");
    missing_provider.openai_api_key = None;
    missing_provider
        .save_to_path(&credential_path)
        .expect("remove fixture provider key");
    let requests_before_failure = provider.requests().len();
    let (main_failure, _) = restarted
        .api
        .call(
            reqwest::Method::POST,
            "/api/runs",
            Some(json!({"conversationId":"desktop", "message":"UNAVAILABLE_PROVIDER_MAIN_MARKER"})),
        )
        .await;
    assert!(
        !main_failure.is_success(),
        "Main must reject the unavailable provider too"
    );
    telegram.push_update(telegram_update(
        10,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "UNAVAILABLE_PROVIDER_MARKER",
    ));
    let failure_messages = wait_for_sent_count(&telegram, sent_before_restart + 1).await;
    assert_eq!(
        failure_messages.last().unwrap()["text"],
        "The request could not be started. Check RushDino desktop for details."
    );
    let failure_state: String =
        support::server::wait_until("terminal provider failure receipt", || async {
            let state: String = sqlx::query_scalar(
                "SELECT state FROM telegram_updates WHERE bot_id=? AND update_id=10",
            )
            .bind(123_456_789_i64)
            .fetch_one(&telemetry_db)
            .await
            .expect("read failed Telegram receipt");
            (state == "failed").then_some(state)
        })
        .await;
    assert_eq!(failure_state, "failed");
    assert_eq!(
        provider.requests().len(),
        requests_before_failure,
        "failed provider resolution must not reuse the engine's old provider"
    );
    std::fs::write(&credential_path, saved_credentials).expect("restore fixture credentials");
    artifact["unavailableProviderFailedWithoutRequest"] = json!(true);
    let (thinking_status, thinking) = restarted
        .api
        .call(
            reqwest::Method::PATCH,
            "/api/system/thinking-level",
            Some(json!({"level":"low"})),
        )
        .await;
    assert_eq!(thinking_status, StatusCode::OK);
    assert_eq!(thinking["level"], "low");
    restarted
        .api
        .turn("desktop", "SHARED_MAIN_LOW_EFFORT")
        .await;
    telegram.push_update(telegram_update(
        11,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "PROVIDER_RECOVERED_MARKER",
    ));
    let _ = wait_for_sent_count(&telegram, sent_before_restart + 2).await;
    let recovered_requests = provider.requests();
    assert_eq!(recovered_requests.len(), requests_before_failure + 2);
    for request in &recovered_requests[requests_before_failure..] {
        assert_eq!(request["model"], "gpt-6.1-terra");
        assert_eq!(
            request["reasoning_effort"], "low",
            "new turns on both channels must inherit updated agent settings"
        );
    }
    artifact["mainAndTelegramUpdatedEffort"] = json!("low");
    artifact["providerRecoveredWithoutRestart"] = json!(true);
    support::server::write_artifact("telegram_gateway.json", &artifact);

    telemetry_db.close().await;
    restarted.kill().await;
    fixture_server.abort();
}

#[tokio::test]
async fn telegram_proactive_updates_and_origin_outcomes_survive_restart() {
    const PROGRESS: &str = "Checked the first milestone; waiting for the last result.";
    let telegram = TelegramApi::new(
        vec![telegram_update(
            1,
            AUTHORIZED_USER,
            AUTHORIZED_USER,
            "private",
            "PROACTIVE_REPEAT_MARKER",
        )],
        0,
    );
    telegram.fail_polls_left.store(0, Ordering::SeqCst);
    let provider = ProviderApi::default();
    let (fixture_base, fixture_server) =
        start_fixture_servers(telegram.clone(), provider.clone()).await;
    let home = tempfile::tempdir().unwrap();
    let port = free_port().await;
    write_process_config(home.path(), port, &fixture_base).await;
    let mut server = support::server::start_server(home.path(), port, API_SECRET).await;
    patch_config(&server.api, json!({"telegram":{"enabled":true}})).await;
    wait_for_status(&server.api, "connected").await;
    tokio::time::timeout(Duration::from_secs(30), provider.progress_ready.notified())
        .await
        .expect("model must reach the work after sending progress");
    let sent = wait_for_sent_count(&telegram, 1).await;
    assert_eq!(sent[0]["text"], PROGRESS);
    let db = support::server::open_db(home.path()).await;
    let conversation: String =
        sqlx::query_scalar("SELECT conversation_id FROM telegram_chat_bindings WHERE chat_id=?")
            .bind(AUTHORIZED_USER)
            .fetch_one(&db)
            .await
            .unwrap();
    let detail = server
        .api
        .get(&format!("/api/conversations/{conversation}"))
        .await;
    assert_eq!(
        detail["activeRun"]["state"], "running",
        "progress must arrive before completion"
    );
    assert!(detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["content"] == PROGRESS));
    let requests = provider.requests();
    let in_flight = &requests.last().unwrap()["messages"];
    assert!(
        !in_flight
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == PROGRESS),
        "delivery events must not split model tool-call groups"
    );
    provider.progress_release.notify_one();
    support::server::wait_until("first proactive turn completed", || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT state='completed' FROM telegram_updates WHERE bot_id=123456789 AND update_id=1",
        )
        .fetch_optional(&db)
        .await
        .unwrap()
        .filter(|done| *done)
    })
    .await;
    // Trace data is a lossy projection; clearing it must not duplicate a delivered answer.
    sqlx::query("DELETE FROM trace_message_links WHERE conversation_id=?")
        .bind(&conversation)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE runtime_runs SET trace_id=NULL WHERE conversation_id=?")
        .bind(&conversation)
        .execute(&db)
        .await
        .unwrap();
    let duplicate_results: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM telegram_outbox WHERE update_id=1 AND kind='result'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        duplicate_results, 0,
        "an identical final must not be sent twice"
    );
    let detail = server
        .api
        .get(&format!("/api/conversations/{conversation}"))
        .await;
    assert_eq!(
        detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "assistant" && message["content"] == PROGRESS)
            .count(),
        1,
        "the channel transcript must not show progress and identical final twice"
    );

    telegram.push_update(telegram_update(
        2,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "PROACTIVE_DIFFERENT_MARKER",
    ));
    tokio::time::timeout(Duration::from_secs(30), provider.progress_ready.notified())
        .await
        .unwrap();
    let sent = wait_for_sent_count(&telegram, 2).await;
    assert_eq!(sent[1]["text"], PROGRESS);
    provider.progress_release.notify_one();
    let sent = wait_for_sent_count(&telegram, 3).await;
    assert_eq!(sent[2]["text"], "Final distinct result.");
    let requests_before_outcome = provider.requests().len();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    for (id, destination) in [
        ("telegram-late-outcome", conversation.as_str()),
        ("desktop-only-outcome", "desktop"),
    ] {
        sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES(?,?,'assistant','Linked work completed after the chat turn.',?)")
            .bind(id).bind(destination).bind(chrono::Utc::now().to_rfc3339()).execute(&mut *tx).await.unwrap();
        rushdino_common::user_notifications::record_outcome(&mut tx, id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let sent = wait_for_sent_count(&telegram, 4).await;
    assert_eq!(
        sent[3]["text"],
        "Linked work completed after the chat turn."
    );
    assert_eq!(
        provider.requests().len(),
        requests_before_outcome,
        "an origin-linked outcome needs no additional user message or model run"
    );
    let main_routed: i64 = sqlx::query_scalar("SELECT count(*) FROM telegram_outbox WHERE kind='notification:outcome:desktop-only-outcome'").fetch_one(&db).await.unwrap();
    assert_eq!(
        main_routed, 0,
        "Main-origin work must not be broadcast to a Telegram chat"
    );
    patch_config(&server.api, json!({"telegram":{"allowed_user_ids":[]}})).await;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('revoked-outcome',?,'assistant','Must not be sent after revocation.',?)")
        .bind(&conversation).bind(chrono::Utc::now().to_rfc3339()).execute(&mut *tx).await.unwrap();
    rushdino_common::user_notifications::record_outcome(&mut tx, "revoked-outcome")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    support::server::wait_until("revoked outcome cancelled", || async {
        sqlx::query_scalar::<_, String>(
            "SELECT state FROM telegram_outbox WHERE kind='notification:outcome:revoked-outcome'",
        )
        .fetch_optional(&db)
        .await
        .unwrap()
        .filter(|state| state == "cancelled")
    })
    .await;
    patch_config(
        &server.api,
        json!({"telegram":{"allowed_user_ids":[AUTHORIZED_USER]}}),
    )
    .await;
    let polls = telegram.poll_attempts.load(Ordering::SeqCst);
    server.stop_for_restart().await;
    let restarted = support::server::start_server(home.path(), port, API_SECRET).await;
    wait_for_status(&restarted.api, "connected").await;
    support::server::wait_until("resumed polling", || async {
        (telegram.poll_attempts.load(Ordering::SeqCst) > polls).then_some(())
    })
    .await;
    assert_eq!(
        telegram.sent_messages().len(),
        4,
        "restart must not replay delivered or cancelled notifications"
    );
    assert!(telegram
        .sent_messages()
        .iter()
        .all(|message| message["chat_id"] == AUTHORIZED_USER));
    let metrics = restarted
        .api
        .get("/api/channels/telegram/metrics?range=24h&tzOffsetMinutes=0")
        .await;
    assert_eq!(
        metrics["totals"]["proactiveReplies"], 3,
        "progress and origin-linked outcomes must appear in channel metrics"
    );
    assert_eq!(metrics["totals"]["replies"], 4);
    telegram.failed_sends_left.store(100, Ordering::SeqCst);
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('reset-pending-run','assistant','completed',?,'Reset delivery fixture','openai','gpt-6.1-terra',?,?)")
        .bind(&conversation).bind(chrono::Utc::now().to_rfc3339()).bind(chrono::Utc::now().to_rfc3339()).execute(&mut *tx).await.unwrap();
    let reset_intent = rushdino_common::user_notifications::publish_progress(
        &mut tx,
        &conversation,
        "reset-pending-run",
        "Reset must retract this unsent update.",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    support::server::wait_until("queued progress rejected before reset", || async {
        (telegram.failed_sends.load(Ordering::SeqCst) > 0).then_some(())
    })
    .await;
    patch_config(&restarted.api, json!({"telegram":{"enabled":false}})).await;
    restarted
        .api
        .post(&format!("/api/sessions/{conversation}/reset"), json!({}))
        .await;
    let detail = restarted
        .api
        .get(&format!("/api/conversations/{conversation}"))
        .await;
    assert!(
        detail["messages"].as_array().unwrap().is_empty(),
        "reset must clear progress projections as well as model messages"
    );
    telegram.failed_sends_left.store(0, Ordering::SeqCst);
    patch_config(&restarted.api, json!({"telegram":{"enabled":true}})).await;
    support::server::wait_until("reset notification cancelled", || async {
        sqlx::query_scalar::<_, String>("SELECT state FROM telegram_outbox WHERE id=?")
            .bind(format!("notification:{reset_intent}:0"))
            .fetch_optional(&db)
            .await
            .unwrap()
            .filter(|state| state == "cancelled")
    })
    .await;
    assert_eq!(
        telegram.sent_messages().len(),
        4,
        "a reset must not leak old queued updates later"
    );
    support::server::write_artifact(
        "telegram_proactive.json",
        &json!({
            "progressArrivedWhileRunActive":true,"identicalFinalSuppressed":true,
            "differentFinalDelivered":true,"backgroundOutcomeDelivered":true,
            "mainHistoryNotBroadcast":true,"revocationHonored":true,"restartDidNotReplay":true,
            "messageCount":4,"resetRetractedPendingProgress":true,"dedupIndependentOfTrace":true
        }),
    );
    db.close().await;
    restarted.kill().await;
    fixture_server.abort();
}

#[tokio::test]
async fn telegram_pending_progress_stays_with_its_bot_and_final_waits_for_reconnection() {
    const OTHER_TOKEN: &str = "987654321:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890";
    let telegram = TelegramApi::new(
        vec![telegram_update(
            1,
            AUTHORIZED_USER,
            AUTHORIZED_USER,
            "private",
            "PROACTIVE_REPEAT_MARKER",
        )],
        100,
    );
    telegram.fail_polls_left.store(0, Ordering::SeqCst);
    let provider = ProviderApi::default();
    let (base, fixture) = start_fixture_servers(telegram.clone(), provider.clone()).await;
    let home = tempfile::tempdir().unwrap();
    let port = free_port().await;
    write_process_config(home.path(), port, &base).await;
    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    patch_config(&server.api, json!({"telegram":{"enabled":true}})).await;
    tokio::time::timeout(Duration::from_secs(30), provider.progress_ready.notified())
        .await
        .unwrap();
    support::server::wait_until("unsent progress after rejected Telegram send", || async {
        (telegram.failed_sends.load(Ordering::SeqCst) > 0).then_some(())
    })
    .await;
    let db = support::server::open_db(home.path()).await;
    let (status, _) = server
        .api
        .call(
            reqwest::Method::PATCH,
            "/api/credentials",
            Some(json!({"telegram_bot_token":OTHER_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    support::server::wait_until("replacement bot connected", || async {
        let status = server.api.get("/api/telegram/status").await;
        (status["state"] == "connected" && status["bot_username"] == "replacement_fixture_bot")
            .then_some(())
    })
    .await;
    provider.progress_release.notify_one();
    support::server::wait_until("model turn completed on its original bot", || async {
        sqlx::query_scalar::<_,bool>("SELECT r.state='completed' FROM runtime_runs r JOIN telegram_updates u ON u.run_id=r.id WHERE u.bot_id=123456789 AND u.update_id=1")
            .fetch_optional(&db).await.unwrap().filter(|done|*done)
    }).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let state: String = sqlx::query_scalar(
        "SELECT state FROM telegram_updates WHERE bot_id=123456789 AND update_id=1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        state, "running",
        "a paused original connection must retain a recoverable delivery receipt"
    );
    let rerouted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM telegram_outbox WHERE bot_id=987654321")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(rerouted, 0);
    assert!(telegram.sent_messages().is_empty());
    telegram.failed_sends_left.store(0, Ordering::SeqCst);
    let (status, _) = server
        .api
        .call(
            reqwest::Method::PATCH,
            "/api/credentials",
            Some(json!({"telegram_bot_token":BOT_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    support::server::wait_until("original bot completion recovered", || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT state='completed' FROM telegram_updates WHERE bot_id=123456789 AND update_id=1",
        )
        .fetch_optional(&db)
        .await
        .unwrap()
        .filter(|done| *done)
    })
    .await;
    let sent = wait_for_sent_count(&telegram, 1).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["chat_id"], AUTHORIZED_USER);
    let result: i64 = sqlx::query_scalar("SELECT count(*) FROM telegram_outbox WHERE bot_id=123456789 AND update_id=1 AND kind='result'").fetch_one(&db).await.unwrap();
    assert_eq!(
        result, 0,
        "the original queued progress delivers the identical final once"
    );
    support::server::write_artifact(
        "telegram_proactive_bot_rotation.json",
        &json!({"notRerouted":true,"receiptHeldWhilePaused":true,"reconnectedOriginalBotDeliveredOnce":true}),
    );
    db.close().await;
    server.kill().await;
    fixture.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn telegram_task_workflow_reports_once_after_the_originating_turn_ends() {
    verify_late_task_delivery(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn telegram_task_workflow_recovers_pending_result_without_replaying_it() {
    verify_late_task_delivery(true).await;
}

/// Exercise real inbound chat, authenticated Task admission, script Workflow and HTTP delivery.
/// The second chat catches accidental routing to the most recently used Telegram destination.
async fn verify_late_task_delivery(restart_pending: bool) {
    use super::script_workflows::{fixed_graph, process_body, FIXED_CRITERION};
    use reqwest::Method;
    const OTHER_USER: i64 = AUTHORIZED_USER + 1;
    const TITLE: &str = "Telegram asynchronous result";
    let telegram = TelegramApi::new(Vec::new(), 0);
    let provider = ProviderApi::default();
    let (base, fixture) = start_fixture_servers(telegram.clone(), provider.clone()).await;
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let port = free_port().await;
    write_process_config(home.path(), port, &base).await;
    let path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&path).unwrap();
    config.commands.process.enabled = true;
    config.commands.process.supervisor_path = Some(support::supervisor_helper());
    config.agent.acknowledge_tool_work = false;
    config.save_to_path(&path).unwrap();
    let mut server = support::server::start_server(home.path(), port, API_SECRET).await;
    let db = support::server::open_db(home.path()).await;
    let project = server
        .api
        .post(
            "/api/projects",
            json!({"name":"Telegram late outcome", "path":workspace.path()}),
        )
        .await;
    let project_id = project["id"].as_str().unwrap();
    let process = server
        .api
        .post(
            "/api/processes",
            process_body(0, fixed_graph("fixed-source-proof"), FIXED_CRITERION),
        )
        .await;
    let process_id = process["id"].as_str().unwrap();
    server
        .api
        .post(
            &format!("/api/processes/{process_id}/approve"),
            json!({"expectedVersion":1}),
        )
        .await;
    let request = home.path().join("create-task.json");
    std::fs::write(&request, json!({"commandId":"telegram-late-create", "expectedVersion":0, "title":TITLE,
        "request":"Run the approved script chain and preserve its verified output.", "criteria":[FIXED_CRITERION],
        "projectId":project_id,"workflowSelection":"pinned","preferredProcessId":process_id}).to_string()).unwrap();
    let quoted_request = format!("'{}'", request.to_string_lossy().replace('\'', "'\\''"));
    *provider.async_task_command.lock().unwrap() = Some(format!(
        "curl -fsS -X POST -H \"x-rushdino-caller-token: $RUSHDINO_CALLER_TOKEN\" -H 'content-type: application/json' --data-binary @{quoted_request} {}/api/tasks",
        server.api.base
    ));
    patch_config(
        &server.api,
        json!({"telegram":{"enabled":true,"allowed_user_ids":[AUTHORIZED_USER,OTHER_USER]}}),
    )
    .await;
    wait_for_status(&server.api, "connected").await;
    telegram.push_update(telegram_update(
        1,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "ASYNC_TASK_CREATE_MARKER",
    ));
    let (run, origin): (String,String) = support::server::wait_until("originating Telegram turn completed", || async {
        let completed = sqlx::query_as("SELECT run_id,conversation_id FROM telegram_updates WHERE update_id=1 AND state='completed'")
            .fetch_optional(&db).await.unwrap();
        if completed.is_none() {
            let pending = server.api.get("/api/input-requests").await;
            for request in pending["items"].as_array().unwrap() {
                let spec = &request["payload"]["spec"];
                if spec["title"].as_str().is_some_and(|title| title.ends_with("wants to run a risky command"))
                    && spec["description"].as_str().is_some_and(|description| description.contains("/api/tasks")) {
                    let (status, answer) = server.api.call(Method::POST, &format!("/api/input-requests/{}", request["requestId"].as_str().unwrap()), Some(json!({"status":"submitted","values":{"decision":"allow"}}))).await;
                    assert!(status.is_success(), "{answer}");
                }
            }
        }
        completed
    }).await;
    let tasks = server
        .api
        .get(&format!("/api/tasks?projectId={project_id}"))
        .await;
    let items = tasks["items"].as_array().expect("Task list");
    assert_eq!(
        items.len(),
        1,
        "authenticated Telegram shell must create exactly one Task: {tasks}"
    );
    let task_id = items[0]["id"].as_str().unwrap().to_owned();
    let recorded_origin: Option<String> =
        sqlx::query_scalar("SELECT origin_conversation_id FROM tasks WHERE task_id=?")
            .bind(&task_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(recorded_origin.as_deref(), Some(origin.as_str()));
    assert_eq!(
        server.api.get(&format!("/api/runs/{run}")).await["snapshot"]["state"],
        "completed"
    );
    telegram.push_update(telegram_update(
        2,
        OTHER_USER,
        OTHER_USER,
        "private",
        "SECOND_CHAT_AFTER_TASK_CREATION",
    ));
    let other: String = support::server::wait_until("other Telegram chat completed", || async {
        sqlx::query_scalar(
            "SELECT conversation_id FROM telegram_updates WHERE update_id=2 AND state='completed'",
        )
        .fetch_optional(&db)
        .await
        .unwrap()
    })
    .await;
    assert_ne!(origin, other);
    wait_for_sent_count(&telegram, 2).await;
    support::server::wait_until(
        "ordinary replies and any approval notice delivered",
        || async {
            let pending: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM telegram_outbox WHERE state!='sent' AND state!='cancelled'",
            )
            .fetch_one(&db)
            .await
            .unwrap();
            (pending == 0).then_some(())
        },
    )
    .await;
    let initial_delivery_count = telegram.sent_messages().len();
    let requests_before_work = provider.requests().len();
    let failed_before = telegram.failed_sends.load(Ordering::SeqCst);
    telegram
        .hold_all_sends
        .store(restart_pending, Ordering::SeqCst);
    let start = json!({"commandId":"telegram-late-start","expectedVersion":0,"action":"start"});
    let (status, started) = server
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(start.clone()),
        )
        .await;
    assert!(status.is_success(), "{started}");
    let terminal =
        support::server::wait_until("Task and child Workflow completed after chat", || async {
            let task = server.api.get(&format!("/api/tasks/{task_id}")).await;
            (task["state"] == "completed").then_some(task)
        })
        .await;
    let workflow_id = terminal["phases"][0]["workflowId"].as_str().unwrap();
    let workflow = server
        .api
        .get(&format!("/api/workflows/{workflow_id}"))
        .await;
    assert_eq!(workflow["state"], "completed", "{workflow}");
    let workflow_origin: String =
        sqlx::query_scalar("SELECT conversation_id FROM works WHERE work_id=?")
            .bind(workflow_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(workflow_origin, origin);
    let original_completed: bool =
        sqlx::query_scalar("SELECT state='completed' FROM runtime_runs WHERE id=?")
            .bind(&run)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(original_completed);
    let task_message = format!("task-result-{task_id}");
    let event_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM user_notifications WHERE message_id=? AND conversation_id=?",
    )
    .bind(&task_message)
    .bind(&origin)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(event_count, 1);
    support::server::wait_until("child Workflow result publication completed", || async {
        let published: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_result_messages WHERE work_id=?)",
        )
        .bind(workflow_id)
        .fetch_one(&db)
        .await
        .unwrap();
        published.then_some(())
    })
    .await;
    let child_events:i64=sqlx::query_scalar("SELECT count(*) FROM user_notifications n JOIN workflow_result_messages w ON w.message_id=n.message_id WHERE w.work_id=?")
        .bind(workflow_id).fetch_one(&db).await.unwrap();
    assert_eq!(
        child_events, 0,
        "Task-owned Workflows must not send a second result"
    );
    let kind = format!("notification:outcome:{task_message}");
    let requests_after_completion = provider.requests().len();
    if restart_pending {
        support::server::wait_until("failed Task delivery persisted before restart", || async {
            let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_outbox WHERE kind=? AND state='pending' AND attempts>0)")
                .bind(&kind).fetch_one(&db).await.unwrap();
            (pending && telegram.failed_sends.load(Ordering::SeqCst)>failed_before).then_some(())
        }).await;
        assert_eq!(telegram.sent_messages().len(), initial_delivery_count);
        server.stop_for_restart().await;
        telegram.hold_all_sends.store(false, Ordering::SeqCst);
        server = support::server::start_server(home.path(), port, API_SECRET).await;
        wait_for_status(&server.api, "connected").await;
    }
    let delivered = wait_for_sent_count(&telegram, initial_delivery_count + 1).await;
    let results: Vec<_> = delivered
        .iter()
        .filter(|message| {
            message["text"]
                .as_str()
                .is_some_and(|text| text.contains(TITLE))
        })
        .collect();
    assert_eq!(results.len(), 1, "{delivered:?}");
    assert_eq!(results[0]["chat_id"], AUTHORIZED_USER);
    assert_eq!(
        delivered
            .iter()
            .filter(|message| message["chat_id"] == OTHER_USER)
            .count(),
        1,
        "other chat must only have its own ordinary reply"
    );
    support::server::wait_until("Task notification acknowledged in outbox", || async {
        let rows: Vec<(i64, String)> =
            sqlx::query_as("SELECT chat_id,state FROM telegram_outbox WHERE kind=?")
                .bind(&kind)
                .fetch_all(&db)
                .await
                .unwrap();
        (rows == vec![(AUTHORIZED_USER, "sent".into())]).then_some(())
    })
    .await;
    assert_eq!(
        provider.requests().len(),
        requests_after_completion,
        "pending delivery recovery must not rerun the model"
    );
    // Replay the original command receipt, then restart after a persisted acknowledgement.
    let (replay_status, replay) = server
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(start),
        )
        .await;
    assert!(replay_status.is_success(), "{replay}");
    let polls_before = telegram.poll_attempts.load(Ordering::SeqCst);
    let requests_before_restart = provider.requests().len();
    server.stop_for_restart().await;
    server = support::server::start_server(home.path(), port, API_SECRET).await;
    wait_for_status(&server.api, "connected").await;
    support::server::wait_until("Telegram polling resumed after restart", || async {
        (telegram.poll_attempts.load(Ordering::SeqCst) > polls_before + 1).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(
        telegram.sent_messages().len(),
        initial_delivery_count + 1,
        "replay and restart must not resend Task or Workflow results"
    );
    assert_eq!(
        provider.requests().len(),
        requests_before_restart,
        "delivery recovery must not rerun the model"
    );
    let delivered_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM telegram_outbox WHERE kind=? AND state='sent'")
            .bind(&kind)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(delivered_rows, 1);
    let main_events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM user_notifications WHERE message_id=? AND conversation_id='desktop'",
    )
    .bind(&task_message)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(main_events, 0);
    support::server::write_artifact(
        if restart_pending {
            "telegram_task_workflow_pending_restart.json"
        } else {
            "telegram_task_workflow_late_result.json"
        },
        &json!({"taskId":task_id,"workflowId":workflow_id,"originConversation":origin,"otherConversation":other,
            "originalTurnCompletedBeforeWork":original_completed,"taskCompleted":terminal["state"]=="completed",
            "workflowCompleted":workflow["state"]=="completed","resultDeliveredToOrigin":true,"resultDeliveryCount":delivered_rows,
            "childWorkflowNotificationCount":child_events,"replayedCommandWithoutDuplicate":true,"restartWithoutDuplicate":true,
            "recoveredPendingDelivery":restart_pending,"noModelRerunOnRestart":true,"modelCallsDuringWork":requests_before_restart-requests_before_work}),
    );
    server.kill().await;
    db.close().await;
    fixture.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn telegram_unconfirmed_delivery_is_not_replayed_and_does_not_block_other_replies() {
    let telegram = TelegramApi::new(vec![], 0);
    telegram.fail_polls_left.store(0, Ordering::SeqCst);
    let provider = ProviderApi::default();
    let (fixture_base, fixture_server) = start_fixture_servers(telegram.clone(), provider).await;
    let home = tempfile::tempdir().unwrap();
    let port = free_port().await;
    write_process_config(home.path(), port, &fixture_base).await;
    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    patch_config(&server.api, json!({"telegram":{"enabled":true}})).await;
    wait_for_status(&server.api, "connected").await;
    let db = support::server::open_db(home.path()).await;

    // Telegram accepted chunk 0, but the HTTP success body is not an acknowledgement.
    telegram.lost_ack_mode.store(1, Ordering::SeqCst);
    telegram.push_update(telegram_update(
        1,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "LOST_ACK_LONG",
    ));
    wait_for_sent_count(&telegram, 1).await;
    let first_error = support::server::wait_until("malformed acknowledgement becomes unconfirmed", || async {
        sqlx::query_scalar::<_, Option<String>>("SELECT last_error FROM telegram_outbox WHERE bot_id=123456789 AND update_id=1 AND kind='result' AND chunk_index=0 AND state='uncertain'")
            .fetch_optional(&db).await.unwrap().flatten().filter(|message| !message.is_empty())
    }).await;
    assert!(
        first_error.to_lowercase().contains("confirm"),
        "{first_error}"
    );
    assert!(!first_error.contains(BOT_TOKEN));
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM telegram_outbox WHERE bot_id=123456789 AND update_id=1 AND kind='result' AND chunk_index>0 AND state='pending'")
        .fetch_one(&db).await.unwrap();
    assert!(remaining > 0, "the fixture reply must span multiple chunks");
    server.kill().await;
    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    wait_for_status(&server.api, "connected").await;
    telegram.push_update(telegram_update(
        2,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "INDEPENDENT_AFTER_LOST_ACK",
    ));
    let sent = wait_for_sent_count(&telegram, 2).await;
    assert_eq!(sent[1]["text"], "Fixture answer.");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        telegram.sent_messages().len(),
        2,
        "neither the uncertain chunk nor its later chunks may be resent"
    );
    let chunks: Vec<(i64,String)> = sqlx::query_as("SELECT chunk_index,state FROM telegram_outbox WHERE bot_id=123456789 AND update_id=1 AND kind='result' ORDER BY chunk_index")
        .fetch_all(&db).await.unwrap();
    assert_eq!(chunks[0], (0, "uncertain".into()));
    assert!(chunks.iter().skip(1).all(|(_, state)| state == "pending"));

    // A crash after remote acceptance but before any HTTP response is also ambiguous.
    telegram.lost_ack_mode.store(2, Ordering::SeqCst);
    let accepted = telegram.accepted.notified();
    telegram.push_update(telegram_update(
        3,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "CRASH_AFTER_ACCEPTANCE",
    ));
    tokio::time::timeout(Duration::from_secs(30), accepted)
        .await
        .expect("remote accepted the reply");
    assert_eq!(telegram.sent_messages().len(), 3);
    server.kill().await;
    telegram.release_ack.notify_one();
    let restarted = support::server::start_server(home.path(), port, API_SECRET).await;
    wait_for_status(&restarted.api, "connected").await;
    telegram.push_update(telegram_update(
        4,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        "INDEPENDENT_AFTER_CRASH",
    ));
    let sent = wait_for_sent_count(&telegram, 4).await;
    assert_eq!(sent[3]["text"], "Fixture answer.");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        telegram.sent_messages().len(),
        4,
        "a crash must not replay an accepted reply"
    );
    let crash_state: String = sqlx::query_scalar("SELECT state FROM telegram_outbox WHERE bot_id=123456789 AND update_id=3 AND kind='result' AND chunk_index=0").fetch_one(&db).await.unwrap();
    assert_eq!(crash_state, "uncertain");
    let metrics = restarted
        .api
        .get("/api/channels/telegram/metrics?range=24h&tzOffsetMinutes=0")
        .await;
    assert_eq!(metrics["totals"]["unconfirmedReplies"], 2);
    assert!(metrics["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|conversation| conversation["lastError"]
            .as_str()
            .is_some_and(|error| error.to_lowercase().contains("confirm"))));
    support::server::write_artifact(
        "telegram_unconfirmed_delivery.json",
        &json!({"malformedAckAcceptedOnce":true,"crashAfterAcceptanceAcceptedOnce":true,"laterChunksHeld":true,"independentRepliesDelivered":2,"unconfirmedReplies":metrics["totals"]["unconfirmedReplies"]}),
    );
    db.close().await;
    restarted.kill().await;
    fixture_server.abort();
}
