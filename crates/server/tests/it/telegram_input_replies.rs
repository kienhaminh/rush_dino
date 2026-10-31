//! A Telegram run that needs input asks in its chat and the next message answers it, through
//! the production server and local HTTP fixtures.
//! Writes a repeatable observation record to `$CARGO_TARGET_TMPDIR/telegram_input_replies.json`.
//!
//! Failure modes covered:
//! - the question is a "continue in the desktop app" notice instead of the agent's words;
//! - the answer starts a second run instead of reaching the waiting one, or gets no 👍;
//! - a message from another user, or from the same user in a group, answers someone's question;
//! - a question already answered elsewhere swallows the next Telegram message.

use crate::support;

use std::{
    net::SocketAddr,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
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
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile, TelegramGroupResponseMode},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::Notify};

const BOT_TOKEN: &str = "123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi1234567890";
const BOT_ID: i64 = 123_456_789;
const API_SECRET: &str = "telegram-input-replies-e2e-api-secret";
const OWNER_ID: i64 = 118_004_271;
const OTHER_ID: i64 = 118_004_272;
const GROUP_ID: i64 = -1_001_234_567_895;
const WAIT_MARKER: &str = "REPLY_WAIT_MARKER";
const QUESTION: &str = "Should I commit it to a new branch or straight to main?";

#[derive(Clone, Default)]
struct TelegramApi {
    updates: Arc<Mutex<Vec<Value>>>,
    sent_messages: Arc<Mutex<Vec<Value>>>,
    reactions: Arc<Mutex<Vec<Value>>>,
    update_changed: Arc<Notify>,
}

impl TelegramApi {
    fn push_update(&self, update: Value) {
        self.updates.lock().unwrap().push(update);
        self.update_changed.notify_one();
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
        self.sent_messages.lock().unwrap().clone()
    }

    fn reacted_to(&self, message_id: i64) -> bool {
        self.reactions
            .lock()
            .unwrap()
            .iter()
            .any(|reaction| reaction["message_id"] == message_id)
    }
}

#[derive(Clone, Default)]
struct ProviderApi {
    block_next: Arc<AtomicBool>,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[derive(Clone)]
struct FixtureState {
    telegram: TelegramApi,
    provider: ProviderApi,
}

fn private_update(update_id: i64, user_id: i64, text: &str) -> Value {
    json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id * 10,
            "chat": {"id": user_id, "type": "private"},
            "from": {"id": user_id, "is_bot": false, "first_name": "Fixture"},
            "date": 1_790_000_000,
            "text": text
        }
    })
}

fn group_update(update_id: i64, text: &str) -> Value {
    let text = format!("@rushdino_fixture_bot {text}");
    json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id * 10,
            "chat": {"id": GROUP_ID, "type": "supergroup", "title": "Input Replies E2E"},
            "from": {"id": OWNER_ID, "is_bot": false, "first_name": "Fixture"},
            "date": 1_790_000_000,
            "entities": [{"type": "mention", "offset": 0, "length": "@rushdino_fixture_bot".len()}],
            "text": text
        }
    })
}

async fn telegram_get_me() -> Json<Value> {
    Json(json!({
        "ok": true,
        "result": {
            "id": BOT_ID,
            "is_bot": true,
            "first_name": "RushDino Fixture",
            "username": "rushdino_fixture_bot"
        }
    }))
}

async fn telegram_get_updates(
    State(fixture): State<FixtureState>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> impl IntoResponse {
    let offset = query.get("offset").and_then(|offset| offset.parse().ok());
    telegram_updates_response(&fixture.telegram, offset).await
}

async fn telegram_get_updates_json(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    telegram_updates_response(&fixture.telegram, body["offset"].as_i64()).await
}

async fn telegram_updates_response(api: &TelegramApi, offset: Option<i64>) -> impl IntoResponse {
    let notified = api.update_changed.notified();
    let mut updates = api.updates_at(offset);
    if updates.is_empty() {
        let _ = tokio::time::timeout(Duration::from_millis(100), notified).await;
        updates = api.updates_at(offset);
    }
    Json(json!({"ok": true, "result": updates}))
}

async fn telegram_send_message(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let mut sent = fixture.telegram.sent_messages.lock().unwrap();
    sent.push(body.clone());
    Json(json!({
        "ok": true,
        "result": {
            "message_id": sent.len() as i64,
            "chat": {"id": body["chat_id"]},
            "text": body["text"]
        }
    }))
}

async fn telegram_reaction(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    fixture.telegram.reactions.lock().unwrap().push(body);
    Json(json!({"ok": true, "result": true}))
}

async fn telegram_chat_action() -> impl IntoResponse {
    Json(json!({"ok": true, "result": true}))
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

/// Asks once per turn that carries the wait marker, then echoes the submitted values.
async fn recorded_completions(
    State(fixture): State<FixtureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if fixture.provider.block_next.swap(false, Ordering::SeqCst) {
        fixture.provider.entered.notify_one();
        fixture.provider.release.notified().await;
    }
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let latest_user = messages
        .iter()
        .rposition(|message| message["role"] == "user")
        .unwrap_or(0);
    let latest_text = message_text(&messages[latest_user]);
    let submitted = messages[latest_user..]
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str())
        .filter_map(|content| serde_json::from_str::<Value>(content).ok())
        .find(|result| result["status"] == "submitted");
    let response = match submitted {
        None if latest_text.contains(WAIT_MARKER) => json!({
            "id": "telegram-input-replies-ask",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0,
                "id": format!("call-{}", uuid::Uuid::new_v4().simple()),
                "type": "function",
                "function": {
                    "name": "request_user_input",
                    "arguments": json!({
                        "kind": "question",
                        "prompt": QUESTION,
                        "type": "text",
                        "required": true
                    }).to_string()
                }
            }]}, "finish_reason": "tool_calls"}]
        }),
        submitted => {
            let content = match submitted {
                Some(result) => format!("Carrying on with: {}", result["values"]["answer"]),
                None => format!("Fixture answer to: {latest_text}"),
            };
            json!({
                "id": "telegram-input-replies-answer",
                "object": "chat.completion.chunk",
                "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]
            })
        }
    };
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {response}\n\ndata: [DONE]\n\n"),
    )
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
        .route(
            &format!("/bot{BOT_TOKEN}/setMessageReaction"),
            post(telegram_reaction),
        )
        .route(
            &format!("/bot{BOT_TOKEN}/sendChatAction"),
            post(telegram_chat_action),
        )
        .route("/v1/chat/completions", post(recorded_completions))
        .with_state(FixtureState { telegram, provider });
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind input reply fixture APIs");
    let addr: SocketAddr = listener.local_addr().expect("fixture address");
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("serve input reply fixtures");
    });
    (format!("http://{addr}"), task)
}

async fn write_process_config(home: &Path, port: u16, api_base: &str) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("initialize fixture home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.profiles = vec![ProviderProfile {
        id: "telegram-input-replies-provider".to_owned(),
        name: "Telegram Input Replies Provider".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{api_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "telegram-input-replies-provider".to_owned(),
        model: "fixture-model".to_owned(),
    });
    config.security.hmac_auth_enabled = true;
    config.telegram.enabled = false;
    config.telegram.allowed_user_ids = vec![OWNER_ID, OTHER_ID];
    config.telegram.allowed_group_ids = vec![GROUP_ID];
    config.telegram.group_response_mode = TelegramGroupResponseMode::MentionsOnly;
    config.telegram.api_base_url = api_base.to_owned();
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save test config");

    let mut credentials = CredentialsConfig {
        api_secret: Some(API_SECRET.to_owned()),
        ..CredentialsConfig::default()
    };
    credentials.profiles.insert(
        "telegram-input-replies-provider".to_owned(),
        ProfileSecrets {
            api_key: Some("provider-fixture-key".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    credentials.telegram_bot_token = Some(BOT_TOKEN.to_owned());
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

async fn wait_for_sent(telegram: &TelegramApi, what: &str, chat_id: i64, needle: &str) -> Value {
    support::server::wait_until(what, || async {
        telegram.sent().into_iter().find(|message| {
            message["chat_id"] == chat_id
                && message["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(needle))
        })
    })
    .await
}

/// `(state, response_reason, run_id)` once the update is terminal.
async fn wait_for_update(
    pool: &sqlx::SqlitePool,
    update_id: i64,
) -> (String, Option<String>, Option<String>) {
    support::server::wait_until("Telegram update reaches a terminal state", || async {
        let row: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT state, response_reason, run_id FROM telegram_updates \
             WHERE bot_id=?1 AND update_id=?2",
        )
        .bind(BOT_ID)
        .bind(update_id)
        .fetch_optional(pool)
        .await
        .expect("read Telegram update");
        row.filter(|(state, _, _)| {
            !matches!(
                state.as_str(),
                "received" | "observing" | "dispatching" | "running"
            )
        })
    })
    .await
}

async fn pending_input(api: &support::signed::Signed) -> Option<Value> {
    api.get("/api/input-requests").await["items"]
        .as_array()?
        .iter()
        .find(|request| request["payload"]["spec"]["title"] == QUESTION)
        .cloned()
}

async fn wait_for_pending_input(api: &support::signed::Signed) -> Value {
    support::server::wait_until("Telegram question pending", || pending_input(api)).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn telegram_questions_are_answered_by_the_next_message_in_their_chat() {
    let telegram = TelegramApi::default();
    let provider = ProviderApi::default();
    let (fixture_base, fixture_server) =
        start_fixture_servers(telegram.clone(), provider.clone()).await;
    let home = tempfile::tempdir().expect("create isolated server home");
    let port = free_port().await;
    write_process_config(home.path(), port, &fixture_base).await;
    let server = support::server::start_server(home.path(), port, API_SECRET).await;
    let pool = support::server::open_db(home.path()).await;
    let (status, response) = server
        .api
        .call(
            reqwest::Method::PATCH,
            "/api/config",
            Some(json!({"telegram": {"enabled": true}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "PATCH /api/config: {response}");
    support::server::wait_until("Telegram gateway connected", || async {
        (server.api.get("/api/telegram/status").await["state"] == "connected").then_some(())
    })
    .await;

    // The run asks in its chat, in its own words.
    telegram.push_update(private_update(
        1,
        OWNER_ID,
        &format!("{WAIT_MARKER} draft it"),
    ));
    let question = wait_for_sent(&telegram, "question in the chat", OWNER_ID, QUESTION).await;
    assert_eq!(question["text"], QUESTION);
    assert!(telegram.sent().iter().all(|message| !message["text"]
        .as_str()
        .unwrap_or_default()
        .contains("desktop app")));
    let first_request = wait_for_pending_input(&server.api).await;

    // Someone else's message, and the owner's message in a group, start their own runs.
    telegram.push_update(private_update(2, OTHER_ID, "status please"));
    wait_for_sent(
        &telegram,
        "other user's own reply",
        OTHER_ID,
        "status please",
    )
    .await;
    let (other_state, other_reason, other_run) = wait_for_update(&pool, 2).await;
    assert_eq!(other_state, "completed");
    assert_eq!(other_reason.as_deref(), Some("direct"));
    assert!(other_run.is_some());
    telegram.push_update(group_update(3, "group status"));
    let (_, group_reason, group_run) = wait_for_update(&pool, 3).await;
    assert_eq!(group_reason.as_deref(), Some("direct"));
    assert!(group_run.is_some());
    assert_eq!(
        pending_input(&server.api)
            .await
            .map(|request| request["requestId"].clone()),
        Some(first_request["requestId"].clone()),
        "only the asking user's next message in that chat answers"
    );

    // The owner's next message answers and the same run finishes.
    telegram.push_update(private_update(4, OWNER_ID, "new branch, then open a PR"));
    let carried_on = wait_for_sent(
        &telegram,
        "run resumes with the answer",
        OWNER_ID,
        "Carrying on with",
    )
    .await;
    assert_eq!(
        carried_on["text"],
        "Carrying on with: \"new branch, then open a PR\""
    );
    support::server::wait_until("answer acknowledged", || async {
        telegram.reacted_to(40).then_some(())
    })
    .await;
    let (answer_state, answer_reason, answer_run) = wait_for_update(&pool, 4).await;
    assert_eq!(answer_state, "completed");
    assert_eq!(answer_reason.as_deref(), Some("input_reply"));
    assert_eq!(answer_run, None, "the answer starts no run of its own");
    let (asked_state, _, _) = wait_for_update(&pool, 1).await;
    assert_eq!(asked_state, "completed");
    assert!(pending_input(&server.api).await.is_none());

    // A question answered in the desktop app no longer waits for the chat.
    telegram.push_update(private_update(5, OWNER_ID, &format!("{WAIT_MARKER} again")));
    let second_request = support::server::wait_until("second question pending", || async {
        pending_input(&server.api)
            .await
            .filter(|request| request["requestId"] != first_request["requestId"])
    })
    .await;
    provider.block_next.store(true, Ordering::SeqCst);
    let (status, resolved) = server
        .api
        .call(
            reqwest::Method::POST,
            &format!(
                "/api/input-requests/{}",
                second_request["requestId"].as_str().unwrap()
            ),
            Some(json!({"status": "submitted", "values": {"answer": "from the desktop"}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    tokio::time::timeout(Duration::from_secs(10), provider.entered.notified())
        .await
        .expect("resumed run reaches the provider");
    telegram.push_update(private_update(6, OWNER_ID, "and one more thing"));
    support::server::wait_until("stale-wait message dispatched", || async {
        let state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM telegram_updates WHERE bot_id=?1 AND update_id=6",
        )
        .bind(BOT_ID)
        .fetch_optional(&pool)
        .await
        .expect("read Telegram update");
        state.filter(|state| state != "received")
    })
    .await;
    provider.release.notify_one();
    let (stale_state, stale_reason, stale_run) = wait_for_update(&pool, 6).await;
    assert_eq!(stale_state, "completed");
    assert_eq!(stale_reason.as_deref(), Some("direct"));
    assert!(
        stale_run.is_some(),
        "a stale wait lets the message start a run"
    );
    wait_for_sent(
        &telegram,
        "desktop answer reaches the chat",
        OWNER_ID,
        "from the desktop",
    )
    .await;

    support::server::write_artifact(
        "telegram_input_replies.json",
        &json!({
            "question": question["text"],
            "otherUserStartedOwnRun": other_run.is_some(),
            "groupMessageStartedOwnRun": group_run.is_some(),
            "answer": {
                "reason": answer_reason,
                "runId": answer_run,
                "reacted": true,
                "reply": carried_on["text"]
            },
            "staleWait": {"reason": stale_reason, "startedRun": stale_run.is_some()},
            "sent": telegram.sent()
        }),
    );

    server.kill().await;
    fixture_server.abort();
}
