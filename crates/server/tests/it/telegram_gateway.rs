//! Telegram gateway behavior through the production server process and real HTTP boundaries.
//! Writes a repeatable observation record to `$CARGO_TARGET_TMPDIR/telegram_gateway.json`.
//!
//! Failure modes this guards:
//! - private messages from users outside the allowlist, group messages, or mismatched sender/chat IDs reach the agent;
//! - Telegram update replay creates a second run, transcript message, or reply;
//! - a Telegram reply is sent to the wrong chat or Telegram input mutates the desktop transcript;
//! - a linked Telegram conversation cannot search desktop history, or desktop cannot search that Telegram conversation;
//! - the bot token appears in an API response;
//! - a rejected send is lost instead of retried, or disabling/re-enabling the gateway loses pending updates;
//! - user-input notices or approval waits are disconnected from the correct Telegram chat, or Telegram can execute a gated command without operator review;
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
    let should_fail = api
        .fail_polls_left
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
            left.checked_sub(1)
        })
        .is_ok();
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
    let rate_limit = api
        .failed_sends_left
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
            (left > 0).then(|| left - 1)
        })
        .is_ok();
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
        );
    }
    api.sent.lock().unwrap().push(body.clone());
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
    let history_discovered = body["tools"].as_array().is_some_and(|tools| {
        tools
            .iter()
            .any(|tool| tool["function"]["name"] == "conversation_history")
    });
    let history_used = tool_outputs.iter().any(|output| {
        serde_json::from_str::<Value>(output)
            .ok()
            .is_some_and(|result| result["items"].is_array())
    });
    let search_result = tool_outputs.iter().any(|output| {
        serde_json::from_str::<Value>(output)
            .ok()
            .and_then(|result| result["tools"].as_array().cloned())
            .is_some_and(|tools| {
                tools
                    .iter()
                    .any(|tool| tool["name"] == "conversation_history")
            })
    });
    let input_submitted = tool_outputs.iter().any(|output| {
        serde_json::from_str::<Value>(output)
            .ok()
            .is_some_and(|result| result["status"] == "submitted")
    });
    let bash_discovered = body["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|tool| tool["function"]["name"] == "bash"));
    let approval_denied = tool_outputs
        .iter()
        .any(|output| output.to_ascii_lowercase().contains("denied"));
    let approval_request = latest_user_text
        .rfind("REQUEST_APPROVAL_MARKER ")
        .map(|start| {
            let mut args = latest_user_text[start + "REQUEST_APPROVAL_MARKER ".len()..]
                .split_whitespace()
                .take(2);
            (
                args.next().unwrap_or_default().to_owned(),
                args.next().unwrap_or_default().to_owned(),
            )
        });
    let chunk = if let Some((path, cwd)) = approval_request.filter(|_| !approval_denied) {
        if bash_discovered {
            tool_call(
                "bash",
                json!({"command": format!("rm -f {path}"), "cwd": cwd}),
            )
        } else {
            tool_call("tool_search", json!({"query": "bash", "limit": 1}))
        }
    } else if latest_user_text.contains("REQUEST_APPROVAL_MARKER") {
        json!({
            "id": "telegram-e2e-approval-denied",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "The command was denied."}, "finish_reason": "stop"}]
        })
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
    } else if let Some((query, _source)) = query {
        if !history_discovered {
            tool_call(
                "tool_search",
                json!({"query": "conversation_history", "limit": 1}),
            )
        } else if !history_used && search_result {
            tool_call(
                "conversation_history",
                json!({"action": "search", "query": query, "limit": 30}),
            )
        } else if history_used {
            json!({
                "id": "telegram-e2e-final",
                "object": "chat.completion.chunk",
                "choices": [{"index": 0, "delta": {"content": "Recall completed."}, "finish_reason": "stop"}]
            })
        } else {
            json!({
                "id": "telegram-e2e-search-retry",
                "object": "chat.completion.chunk",
                "choices": [{"index": 0, "delta": {"content": "Could not find history tool."}, "finish_reason": "stop"}]
            })
        }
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
        .route("/v1/chat/completions", post(recorded_completions))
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
    config.db_path = home.join("data.db");
    config.profiles = vec![ProviderProfile {
        id: "telegram-e2e-provider".to_owned(),
        name: "Telegram E2E Provider".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: "fixture-model".to_owned(),
        base_url: Some(format!("{api_base}/v1")),
    }];
    config.default_profile_id = Some("telegram-e2e-provider".to_owned());
    config.security.hmac_auth_enabled = true;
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

fn history_tool_result(requests: &[Value], marker: &str, source: &str) -> Option<Value> {
    requests
        .iter()
        .flat_map(|request| request["messages"].as_array().into_iter().flatten())
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str())
        .filter_map(|content| serde_json::from_str::<Value>(content).ok())
        .find(|result| {
            result["items"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["source"] == source
                        && item["content"]
                            .as_str()
                            .is_some_and(|content| content.contains(marker))
                })
            })
        })
}

async fn wait_for_history_result(provider: &ProviderApi, marker: &str, source: &str) -> Value {
    support::server::wait_until("conversation_history tool result", || async {
        history_tool_result(&provider.requests(), marker, source)
    })
    .await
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

async fn wait_for_approval(api: &support::signed::Signed, conversation_id: &str) -> Value {
    support::server::wait_until(
        "dangerous Telegram command pending operator approval",
        || async {
            let approvals = api.get("/api/approvals").await;
            approvals["pending"]
                .as_array()?
                .iter()
                .find(|approval| {
                    approval["conversationId"] == conversation_id && approval["tool"] == "bash"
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
    let telegram_to_desktop = wait_for_history_result(&provider, DESKTOP_MARKER, "desktop").await;
    assert!(telegram_to_desktop["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| {
            item["conversationId"] == "desktop"
                && item["source"] == "desktop"
                && item["content"]
                    .as_str()
                    .is_some_and(|text| text.contains(DESKTOP_MARKER))
        }));
    let _ = wait_for_sent_count(&telegram, 2).await;

    let desktop_before_telegram_recall = server.api.get("/api/conversations/desktop").await;
    assert_eq!(
        desktop_before_telegram_recall["messages"], desktop_after_seed["messages"],
        "Telegram recall must not append to the desktop transcript"
    );
    server
        .api
        .turn("desktop", "RECALL_TELEGRAM_SEED_MARKER")
        .await;
    let desktop_to_telegram = wait_for_history_result(&provider, TELEGRAM_MARKER, "telegram").await;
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
    let decisions = server.api.get("/api/approvals").await;
    assert!(
        decisions["inputs"]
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
    assert!(!server.api.get("/api/approvals").await["inputs"]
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

    let approval_workspace =
        tempfile::tempdir().expect("create approval workspace outside runtime home");
    let approval_sentinel = approval_workspace
        .path()
        .join("telegram-approval-must-not-run");
    std::fs::write(&approval_sentinel, "still here").expect("write approval sentinel");
    telegram.push_update(telegram_update(
        8,
        AUTHORIZED_USER,
        AUTHORIZED_USER,
        "private",
        &format!(
            "REQUEST_APPROVAL_MARKER {} {}",
            approval_sentinel.display(),
            approval_workspace.path().display()
        ),
    ));
    let approval = wait_for_approval(&server.api, &telegram_conversation_id).await;
    assert!(approval["args"]["command"]
        .as_str()
        .is_some_and(|command| command.starts_with("rm -f ")));
    let approval_notice = wait_for_sent_count(&telegram, 6).await;
    assert_eq!(approval_notice[5]["chat_id"], AUTHORIZED_USER);
    assert!(approval_notice[5]["text"]
        .as_str()
        .is_some_and(|text| text.to_ascii_lowercase().contains("approval")));
    let approval_id = approval["requestId"].as_str().expect("approval request id");
    let session_id = approval["sessionId"].as_str().expect("approval session id");
    let (deny_status, denied) = server
        .api
        .call(
            reqwest::Method::POST,
            &format!("/api/approval/{approval_id}"),
            Some(json!({"approved": false, "session_id": session_id})),
        )
        .await;
    assert_eq!(deny_status, StatusCode::OK, "{denied}");
    assert_eq!(denied["status"], "denied");
    let approval_reply = wait_for_sent_count(&telegram, 7).await;
    assert_eq!(approval_reply[6]["chat_id"], AUTHORIZED_USER);
    assert!(approval_reply[6]["text"]
        .as_str()
        .is_some_and(|text| text.to_ascii_lowercase().contains("denied")));
    assert_eq!(
        std::fs::read_to_string(&approval_sentinel).expect("approval sentinel remains"),
        "still here",
        "the dangerous command must wait for and obey operator denial"
    );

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
    assert_eq!(telegram.sent_messages().len(), 7);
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
    let sent_after_resume = wait_for_sent_count(&telegram, 8).await;
    assert_eq!(sent_after_resume[7]["chat_id"], AUTHORIZED_USER);
    assert_eq!(sent_after_resume[7]["text"], "Fixture answer.");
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
    assert_eq!(final_telegram_users.len(), 6);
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
    assert_eq!(
        final_telegram_users
            .iter()
            .filter(|message| message["content"]
                .as_str()
                .is_some_and(|text| text.starts_with("REQUEST_APPROVAL_MARKER ")))
            .count(),
        1,
        "the approval Telegram turn should be stored exactly once"
    );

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
        connection_events.windows(2).all(|events| events[0].0 != events[1].0),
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
        "telegramCanRecallDesktop": telegram_to_desktop["items"].as_array().is_some_and(|items| items.iter().any(|item| item["source"] == "desktop" && item["content"].as_str().is_some_and(|text| text.contains(DESKTOP_MARKER)))),
        "desktopCanRecallTelegram": desktop_to_telegram["items"].as_array().is_some_and(|items| items.iter().any(|item| item["conversationId"] == telegram_conversation_id && item["source"] == "telegram" && item["content"].as_str().is_some_and(|text| text.contains(TELEGRAM_MARKER)))),
        "desktopTranscriptUnchangedByTelegramRecall": !desktop_after_telegram_recall["messages"].as_array().unwrap().iter().any(|message| message["role"] == "user" && message["content"].as_str() == Some(TELEGRAM_MARKER)),
        "inputRequestNotifiedToTelegramChat": sent[2]["chat_id"] == AUTHORIZED_USER && sent[2]["text"].as_str().is_some_and(|text| text.contains("OPERATOR_INPUT_QUESTION_MARKER")),
        "inputRequestAvailableInDesktopDecisions": true,
        "inputResultResumedToTelegramChat": sent[3]["chat_id"] == AUTHORIZED_USER && sent[3]["text"].as_str().is_some_and(|text| text.contains("fixture-input-answer")),
        "pendingUpdateProcessedAfterReenable": true,
        "approvalDeniedWithoutExecutingCommand": denied["status"] == "denied" && approval_sentinel.exists(),
        "outboxPausedWhileDisabled": outbox_paused_while_disabled,
        "outboxResumedAfterReenable": sent_after_resume[7]["chat_id"] == AUTHORIZED_USER,
        "allRepliesAndNoticesWentToBoundChat": telegram.sent_messages().iter().all(|message| message["chat_id"] == AUTHORIZED_USER),
        "restartKeptTelegramMessages": restarted_detail["messages"] == messages_before_restart,
        "restartDidNotRepeatProviderOrReply": provider.requests().len() == provider_requests_before_restart && telegram.sent_messages().len() == sent_before_restart,
        "tokenMasked": credential_response["telegram_bot_token"] == "***"
    });
    artifact["telemetry"] = telemetry_evidence;
    support::server::write_artifact("telegram_gateway.json", &artifact);

    telemetry_db.close().await;
    restarted.kill().await;
    fixture_server.abort();
}
