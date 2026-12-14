use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
};

use axum::{
    body::Bytes,
    extract::{Path as AxumPath, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{self, signed::Signed};

pub(crate) const VALID_TOKEN: &str = "987654:TEST_TELEGRAM_BOT_TOKEN_12345";
pub(crate) const SECOND_TOKEN: &str = "876543:SECOND_TELEGRAM_BOT_TOKEN_12345";

#[derive(Default)]
pub(crate) struct MockTelegramState {
    pub(crate) updates: Mutex<Vec<Value>>,
    pub(crate) unexpected_requests: std::sync::atomic::AtomicUsize,
    pub(crate) profile_photos: Mutex<Vec<(bool, Bytes)>>,
    pub(crate) sent_messages: Mutex<Vec<(i64, String)>>,
    pub(crate) second_updates: Mutex<Vec<Value>>,
    pub(crate) sent_accounts: Mutex<Vec<String>>,
    pub(crate) sent_deliveries: Mutex<Vec<(String, Value)>>,
    pub(crate) sent_receipts: Mutex<Vec<(i64, i64, String)>>,
    pub(crate) reactions: Mutex<Vec<(String, Value)>>,
    pub(crate) sent_photos: Mutex<Vec<(String, Value)>>,
    pub(crate) uploaded_photos: Mutex<Vec<(String, Bytes)>>,
    pub(crate) sent_videos: Mutex<Vec<(String, Bytes)>>,
    pub(crate) chat_actions: Mutex<Vec<(String, Value)>>,
    pub(crate) callback_answers: Mutex<Vec<(String, Value)>>,
    pub(crate) files: Mutex<HashMap<String, (String, Bytes)>>,
    pub(crate) file_requests: Mutex<Vec<String>>,
    pub(crate) file_downloads: Mutex<Vec<String>>,
    pub(crate) edits: Mutex<Vec<(String, Value)>>,
    pub(crate) polls: Mutex<Vec<(String, Value)>>,
    pub(crate) pins: Mutex<Vec<(bool, String, Value)>>,
    pub(crate) llm: support::tool_llm::Llm,
    pub(crate) membership_requests: Mutex<Vec<Value>>,
    pub(crate) membership_responses: Mutex<HashMap<i64, VecDeque<(StatusCode, Value)>>>,
    pub(crate) deleted_groups: Mutex<HashSet<i64>>,
    pub(crate) requests: support::tool_llm::Requests,
    pub(crate) responder: Arc<Mutex<Option<support::tool_llm::Responder>>>,
    pub(crate) tool_responder: Arc<Mutex<Option<support::tool_llm::ToolResponder>>>,
}

async fn mock_get_file(
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let id = body["file_id"].as_str().unwrap_or_default().to_owned();
    tg.file_requests.lock().unwrap().push(id.clone());
    match tg.files.lock().unwrap().get(&id) {
        Some((path, bytes)) => (
            StatusCode::OK,
            Json(json!({"ok": true, "result": {"file_path": path, "file_size": bytes.len()}})),
        ),
        None => (StatusCode::NOT_FOUND, Json(json!({"ok": false}))),
    }
}

async fn mock_download_file(
    AxumPath((_bot, path)): AxumPath<(String, String)>,
    State(tg): State<Arc<MockTelegramState>>,
) -> (StatusCode, Bytes) {
    tg.file_downloads.lock().unwrap().push(path.clone());
    tg.files
        .lock()
        .unwrap()
        .values()
        .find(|(p, _)| *p == path)
        .map(|(_, bytes)| (StatusCode::OK, bytes.clone()))
        .unwrap_or((StatusCode::NOT_FOUND, Bytes::new()))
}

async fn mock_edit_message(
    AxumPath(bot): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    tg.edits.lock().unwrap().push((bot, body.clone()));
    Json(json!({"ok": true, "result": {"message_id": body["message_id"]}}))
}

async fn mock_send_poll(
    AxumPath(bot): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    tg.polls.lock().unwrap().push((bot, body));
    Json(json!({"ok": true, "result": {"message_id": 3001}}))
}

async fn mock_pin_message(
    AxumPath(bot): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    tg.pins.lock().unwrap().push((true, bot, body));
    Json(json!({"ok":true,"result":true}))
}

async fn mock_unpin_message(
    AxumPath(bot): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    tg.pins.lock().unwrap().push((false, bot, body));
    Json(json!({"ok":true,"result":true}))
}

async fn mock_get_chat_member(
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let chat_id = body["chat_id"].as_i64().unwrap();
    tg.membership_requests.lock().unwrap().push(body);
    if let Some(response) = tg
        .membership_responses
        .lock()
        .unwrap()
        .get_mut(&chat_id)
        .and_then(VecDeque::pop_front)
    {
        return (response.0, Json(response.1));
    }
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"ok": false, "error_code": 500, "description": "Temporary failure"})),
    )
}

async fn mock_get_chat_member_count(
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if tg
        .deleted_groups
        .lock()
        .unwrap()
        .contains(&body["chat_id"].as_i64().unwrap())
    {
        return (
            StatusCode::FORBIDDEN,
            Json(
                json!({"ok": false, "error_code": 403, "description": "Forbidden: the group chat was deleted"}),
            ),
        );
    }
    (StatusCode::OK, Json(json!({"ok": true, "result": 3})))
}

async fn mock_get_me(AxumPath(bot_seg): AxumPath<String>) -> (StatusCode, Json<Value>) {
    if bot_seg == format!("bot{VALID_TOKEN}") {
        (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "result": {
                    "id": 42,
                    "is_bot": true,
                    "first_name": "Dino Bot",
                    "username": "rushdino_test_bot"
                }
            })),
        )
    } else if bot_seg == format!("bot{SECOND_TOKEN}") {
        (
            StatusCode::OK,
            Json(json!({"ok": true, "result": {
                "id": 43, "is_bot": true, "first_name": "Sales Bot", "username": "sales_test_bot"
            }})),
        )
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "ok": false,
                "error_code": 401,
                "description": "Unauthorized"
            })),
        )
    }
}

async fn mock_get_updates(
    AxumPath(bot_seg): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if bot_seg != format!("bot{VALID_TOKEN}") && bot_seg != format!("bot{SECOND_TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error_code": 401 })),
        );
    }
    let offset = body["offset"].as_i64().unwrap_or(0);
    let matching: Vec<Value> = {
        let updates = if bot_seg == format!("bot{SECOND_TOKEN}") {
            tg.second_updates.lock().unwrap()
        } else {
            tg.updates.lock().unwrap()
        };
        updates
            .iter()
            .filter(|u| u["update_id"].as_i64().unwrap_or(0) >= offset)
            .cloned()
            .collect()
    };
    if matching.is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "result": matching })),
    )
}

async fn mock_send_message(
    AxumPath(bot_seg): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if bot_seg != format!("bot{VALID_TOKEN}") && bot_seg != format!("bot{SECOND_TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error_code": 401 })),
        );
    }
    tg.sent_deliveries
        .lock()
        .unwrap()
        .push((bot_seg.clone(), body.clone()));
    tg.sent_accounts.lock().unwrap().push(bot_seg);
    let chat_id = body["chat_id"].as_i64().unwrap_or_default();
    let text = body["text"].as_str().unwrap_or_default().to_owned();
    let message_id = {
        let mut sent = tg.sent_messages.lock().unwrap();
        sent.push((chat_id, text.clone()));
        // Leave IDs between bot posts for the humans sharing the Telegram chat.
        1001 + 10 * (sent.len() as i64 - 1)
    };
    tg.sent_receipts
        .lock()
        .unwrap()
        .push((chat_id, message_id, text));
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "result": { "message_id": message_id } })),
    )
}

async fn mock_send_photo(
    AxumPath(bot_seg): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    if let Ok(json) = serde_json::from_slice(&body) {
        tg.sent_photos.lock().unwrap().push((bot_seg, json));
    } else {
        tg.uploaded_photos.lock().unwrap().push((bot_seg, body));
    }
    (
        StatusCode::OK,
        Json(json!({"ok": true, "result": {"message_id": 2001}})),
    )
}

async fn mock_send_video(
    AxumPath(bot_seg): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    tg.sent_videos.lock().unwrap().push((bot_seg, body));
    (
        StatusCode::OK,
        Json(json!({"ok": true, "result": {"message_id": 2002}})),
    )
}

async fn mock_send_chat_action(
    AxumPath(bot_seg): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    tg.chat_actions.lock().unwrap().push((bot_seg, body));
    (StatusCode::OK, Json(json!({"ok": true, "result": true})))
}

async fn mock_answer_callback_query(
    AxumPath(bot_seg): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    tg.callback_answers.lock().unwrap().push((bot_seg, body));
    (StatusCode::OK, Json(json!({"ok": true, "result": true})))
}

async fn mock_set_profile_photo(
    AxumPath(bot): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    body: Bytes,
) -> Json<Value> {
    tg.profile_photos
        .lock()
        .unwrap()
        .push((bot == format!("bot{VALID_TOKEN}"), body));
    Json(json!({"ok": true, "result": true}))
}

async fn mock_set_message_reaction(
    AxumPath(bot_seg): AxumPath<String>,
    State(tg): State<Arc<MockTelegramState>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if bot_seg != format!("bot{VALID_TOKEN}") && bot_seg != format!("bot{SECOND_TOKEN}") {
        return (StatusCode::UNAUTHORIZED, Json(json!({"ok": false})));
    }
    tg.reactions.lock().unwrap().push((bot_seg, body));
    (StatusCode::OK, Json(json!({"ok": true, "result": true})))
}

pub(crate) async fn serve(
    llm: support::tool_llm::Llm,
) -> (Arc<MockTelegramState>, support::signed::OwnedServer) {
    let tg_state = Arc::new(MockTelegramState {
        llm: llm.clone(),
        requests: llm.requests.clone(),
        responder: llm.responder.clone(),
        tool_responder: llm.tool_responder.clone(),
        ..Default::default()
    });
    let tg_app = Router::new()
        .route("/:bot/getMe", get(mock_get_me))
        .route("/:bot/getUpdates", post(mock_get_updates))
        .route("/:bot/getChatMember", post(mock_get_chat_member))
        .route("/:bot/getChatMemberCount", post(mock_get_chat_member_count))
        .route("/:bot/sendMessage", post(mock_send_message))
        .route("/:bot/getFile", post(mock_get_file))
        .route("/file/:bot/*path", get(mock_download_file))
        .route("/:bot/editMessageText", post(mock_edit_message))
        .route("/:bot/sendPoll", post(mock_send_poll))
        .route("/:bot/pinChatMessage", post(mock_pin_message))
        .route("/:bot/unpinChatMessage", post(mock_unpin_message))
        .route("/:bot/sendPhoto", post(mock_send_photo))
        .route("/:bot/sendVideo", post(mock_send_video))
        .route("/:bot/sendChatAction", post(mock_send_chat_action))
        .route(
            "/:bot/answerCallbackQuery",
            post(mock_answer_callback_query),
        )
        .route("/:bot/setMyProfilePhoto", post(mock_set_profile_photo))
        .route("/:bot/setMessageReaction", post(mock_set_message_reaction))
        .fallback(|State(tg): State<Arc<MockTelegramState>>| async move {
            tg.unexpected_requests
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            StatusCode::NOT_FOUND
        })
        .with_state(tg_state.clone());
    let tg_server = support::signed::OwnedServer::start(tg_app).await;
    (tg_state, tg_server)
}

/// The tool names offered to the model in the requests whose last message contains `marker`.
pub(crate) fn tools_offered(tg: &MockTelegramState, marker: &str) -> Vec<Vec<String>> {
    tg.requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| {
            body["messages"]
                .as_array()
                .and_then(|messages| messages.last())
                .is_some_and(|last| last.to_string().contains(marker))
        })
        .map(|body| {
            body["tools"]
                .as_array()
                .map(|tools| {
                    tools
                        .iter()
                        .filter_map(|tool| {
                            tool["function"]["name"]
                                .as_str()
                                .or_else(|| tool["name"].as_str())
                                .map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect()
}

pub(crate) fn push_dm(tg: &MockTelegramState, update: i64, chat: i64, text: &str) {
    tg.updates.lock().unwrap().push(json!({
        "update_id": update,
        "message": {
            "message_id": update, "chat": { "id": chat, "type": "private" },
            "from": { "id": chat, "is_bot": false }, "text": text,
        }
    }));
}

pub(crate) async fn pair_dm(
    api: &Signed,
    tg: &MockTelegramState,
    bot: &str,
    update: i64,
    chat: i64,
) {
    let path = format!("/api/agents/{bot}/telegram");
    let (status, connected) = api
        .call(Method::PUT, &path, Some(json!({ "botToken": VALID_TOKEN })))
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    let code = connected["pairingCode"].as_str().expect("code");
    push_dm(tg, update, chat, &format!("/pair {code}"));
    let (_, paired) = support::eventually(
        || api.call(Method::GET, &path, None),
        |(_, body)| body["allowedChatId"] == chat,
    )
    .await;
    assert_eq!(paired["allowedChatId"], chat, "{paired}");
}

pub(crate) fn group_update(update_id: i64, message_id: i64, from: Value, text: &str) -> Value {
    json!({
        "update_id": update_id,
        "message": {
            "message_id": message_id,
            "chat": { "id": -500, "type": "group", "title": "VIP customers" },
            "from": from,
            "text": text
        }
    })
}

pub(crate) fn group_membership_update(update_id: i64, old: Value, new: Value) -> Value {
    json!({
        "update_id": update_id,
        "my_chat_member": {
            "chat": { "id": -500, "type": "supergroup", "title": "VIP customers" },
            "from": { "id": 777, "is_bot": false, "first_name": "Operator" },
            "date": 1700000000,
            "old_chat_member": old,
            "new_chat_member": new
        }
    })
}
