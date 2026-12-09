use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{
    extract::{Path as AxumPath, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{self, signed::Signed};

const SECRET: &str = "telegram-it-operator-secret";
const VALID_TOKEN: &str = "987654:TEST_TELEGRAM_BOT_TOKEN_12345";
const BAD_TOKEN: &str = "111222:REJECTED_SECRET_TOKEN_99999";

#[derive(Default)]
struct MockTelegramState {
    updates: Mutex<Vec<Value>>,
    sent_messages: Mutex<Vec<(i64, String)>>,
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
    if bot_seg != format!("bot{VALID_TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error_code": 401 })),
        );
    }
    let offset = body["offset"].as_i64().unwrap_or(0);
    let matching: Vec<Value> = {
        let updates = tg.updates.lock().unwrap();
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
    if bot_seg != format!("bot{VALID_TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error_code": 401 })),
        );
    }
    let chat_id = body["chat_id"].as_i64().unwrap_or_default();
    let text = body["text"].as_str().unwrap_or_default().to_owned();
    let message_id = {
        let mut sent = tg.sent_messages.lock().unwrap();
        sent.push((chat_id, text));
        sent.len() as i64 + 1000
    };
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "result": { "message_id": message_id } })),
    )
}

async fn start_env(
    home: &Path,
) -> (
    Signed,
    rushdino_server::AppState,
    Arc<MockTelegramState>,
    support::signed::OwnedServer,
    support::signed::OwnedServer,
    support::signed::OwnedServer,
    support::tool_llm::Llm,
) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let (llm_handle, llm_server) = support::tool_llm::serve_llm().await;
    *llm_handle.responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        let text = last["content"].as_str().unwrap_or("");
        if text.contains("hello from telegram") {
            Some("Hello back from Dino".to_owned())
        } else {
            None
        }
    }));

    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "offline".to_owned(),
        name: "offline".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.chat_model_choice = Some(support::chat_on("offline", "gpt-6.1-terra"));
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        profiles: [(
            "offline".to_owned(),
            ProfileSecrets {
                access_token: Some("test-provider-key".to_owned()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };

    let (app, state) = support::build_test_app_with_state(home, config, credentials).await;
    let tg_state = Arc::new(MockTelegramState::default());
    let tg_app = Router::new()
        .route("/:bot/getMe", get(mock_get_me))
        .route("/:bot/getUpdates", post(mock_get_updates))
        .route("/:bot/sendMessage", post(mock_send_message))
        .with_state(tg_state.clone());
    let tg_server = support::signed::OwnedServer::start(tg_app).await;
    state.set_telegram_api_base_for_tests(&tg_server.base).await;

    let server = support::signed::OwnedServer::start(app).await;
    let api = Signed::new(server.base.clone(), SECRET);
    (
        api, state, tg_state, server, llm_server, tg_server, llm_handle,
    )
}

/// The tool names offered to the model in the requests whose last message contains `marker`.
fn tools_offered(llm: &support::tool_llm::Llm, marker: &str) -> Vec<Vec<String>> {
    llm.requests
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

#[tokio::test]
async fn per_bot_telegram_connects_pairs_private_dm_and_routes_messages() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server, _llm_handle) = start_env(home.path()).await;

    // 1. Rejected token returns 400 without leaking the raw secret token.
    let (status, bad_res) = api
        .call(
            Method::PUT,
            "/api/agents/main/telegram",
            Some(json!({ "botToken": BAD_TOKEN })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_res}");
    assert!(!bad_res.to_string().contains(BAD_TOKEN));

    // 2. Valid token verifies via getMe, stores token only in credentials.toml, masks on GET /api/credentials, and issues a pairing code.
    let (status, connected) = api
        .call(
            Method::PUT,
            "/api/agents/main/telegram",
            Some(json!({ "botToken": VALID_TOKEN })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    assert_eq!(connected["state"], "pairing");
    assert_eq!(connected["botUsername"], "rushdino_test_bot");
    assert_eq!(connected["paired"], false);
    assert_eq!(connected["tokenConfigured"], true);
    let pairing_code = connected["pairingCode"]
        .as_str()
        .expect("pairingCode")
        .to_owned();
    assert_eq!(pairing_code.len(), 6);

    let saved_creds =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).expect("creds");
    assert_eq!(
        saved_creds
            .telegram_bot_tokens
            .get("main")
            .map(String::as_str),
        Some(VALID_TOKEN)
    );
    let (cred_status, cred_json) = api.call(Method::GET, "/api/credentials", None).await;
    assert_eq!(cred_status, StatusCode::OK);
    assert_eq!(cred_json["telegram_bot_tokens"]["main"], "***");
    assert!(!cred_json.to_string().contains(VALID_TOKEN));

    // 3. Unpaired DM, group /pair, and wrong /pair code are ignored (fail closed).
    tg.updates.lock().unwrap().extend([
        json!({
            "update_id": 10,
            "message": {
                "chat": { "id": 999, "type": "private", "username": "stranger" },
                "from": { "is_bot": false, "username": "stranger" },
                "text": "hello before pairing"
            }
        }),
        json!({
            "update_id": 11,
            "message": {
                "chat": { "id": -1001, "type": "group" },
                "from": { "is_bot": false, "username": "operator" },
                "text": format!("/pair {pairing_code}")
            }
        }),
        json!({
            "update_id": 12,
            "message": {
                "chat": { "id": 777, "type": "private", "username": "operator" },
                "from": { "is_bot": false, "username": "operator" },
                "text": "/pair WRONG1"
            }
        }),
    ]);
    let cursor: i64 = support::eventually(
        || {
            let pool = state.pool();
            async move {
                sqlx::query_scalar::<_, i64>(
                    "SELECT last_update_id FROM bot_telegram_connections WHERE agent_id = 'main'",
                )
                .fetch_one(pool.as_ref())
                .await
                .unwrap_or(0)
            }
        },
        |cursor| *cursor >= 12,
    )
    .await;
    assert_eq!(cursor, 12);
    assert!(tg.sent_messages.lock().unwrap().is_empty());

    // 4. Valid private DM /pair <CODE> pairs chat 777 and sends confirmation.
    tg.updates.lock().unwrap().push(json!({
        "update_id": 13,
        "message": {
            "chat": { "id": 777, "type": "private", "username": "operator" },
            "from": { "is_bot": false, "username": "operator" },
            "text": format!("/pair {}", pairing_code.to_lowercase())
        }
    }));
    let after_pair = support::eventually(
        || api.call(Method::GET, "/api/agents/main/telegram", None),
        |(_, body)| body["state"] == "connected",
    )
    .await;
    assert_eq!(after_pair.0, StatusCode::OK);
    assert_eq!(after_pair.1["state"], "connected");
    assert_eq!(after_pair.1["paired"], true);
    assert_eq!(after_pair.1["allowedChatId"], 777);
    assert_eq!(after_pair.1["allowedUsername"], "operator");
    assert!(after_pair.1["pairingCode"].is_null());
    {
        let sent = tg.sent_messages.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, 777);
        assert!(sent[0].1.contains("Connected to"));
    }

    // 5. Paired DM runs through Dino and sends reply; stranger DM is still ignored.
    tg.updates.lock().unwrap().extend([
        json!({
            "update_id": 14,
            "message": {
                "chat": { "id": 999, "type": "private", "username": "stranger" },
                "from": { "is_bot": false, "username": "stranger" },
                "text": "hello from telegram"
            }
        }),
        json!({
            "update_id": 15,
            "message": {
                "chat": { "id": 777, "type": "private", "username": "operator" },
                "from": { "is_bot": false, "username": "operator" },
                "text": "hello from telegram"
            }
        }),
    ]);
    let reply_count = support::eventually(
        || {
            let tg = tg.clone();
            async move { tg.sent_messages.lock().unwrap().len() }
        },
        |len| *len >= 2,
    )
    .await;
    assert_eq!(reply_count, 2);
    {
        let sent = tg.sent_messages.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1].0, 777);
        assert_eq!(sent[1].1, "Hello back from Dino");
    }

    // 6. Disconnect removes token from credentials.toml and clears DB row.
    let (status, disconnected) = api
        .call(Method::DELETE, "/api/agents/main/telegram", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disconnected["state"], "disconnected");
    assert_eq!(disconnected["tokenConfigured"], false);
    let reloaded =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).expect("creds");
    assert!(!reloaded.telegram_bot_tokens.contains_key("main"));
}

async fn connect_and_pair_main(api: &Signed, tg: &MockTelegramState) {
    let (status, connected) = api
        .call(
            Method::PUT,
            "/api/agents/main/telegram",
            Some(json!({ "botToken": VALID_TOKEN })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    let code = connected["pairingCode"].as_str().expect("code").to_owned();
    tg.updates.lock().unwrap().push(json!({
        "update_id": 1,
        "message": {
            "message_id": 1,
            "chat": { "id": 777, "type": "private", "username": "operator" },
            "from": { "id": 777, "is_bot": false, "username": "operator", "first_name": "Op" },
            "text": format!("/pair {code}")
        }
    }));
    support::eventually(
        || api.call(Method::GET, "/api/agents/main/telegram", None),
        |(_, body)| body["state"] == "connected",
    )
    .await;
}

fn group_update(update_id: i64, message_id: i64, from: Value, text: &str) -> Value {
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

#[tokio::test]
async fn a_group_waits_for_review_then_the_lead_bot_answers_it_with_its_own_account() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server, llm) = start_env(home.path()).await;
    connect_and_pair_main(&api, &tg).await;
    let sent_before = tg.sent_messages.lock().unwrap().len();
    let customer = json!({ "id": 55, "is_bot": false, "username": "anna", "first_name": "Anna" });

    // 1. A new group is held as pending: nobody answers, and it asks for attention.
    tg.updates.lock().unwrap().push(group_update(
        2,
        10,
        customer.clone(),
        "hello from telegram, is anyone there?",
    ));
    let (_, channels) = support::eventually(
        || api.call(Method::GET, "/api/channels", None),
        |(_, body)| body[0]["heldCount"] == 1,
    )
    .await;
    let channel = &channels[0];
    assert_eq!(channel["state"], "pending");
    assert_eq!(channel["kind"], "group");
    assert_eq!(channel["title"], "VIP customers");
    assert_eq!(channel["headline"], "");
    assert_eq!(channel["summary"], "");
    assert_eq!(channel["summaryUpdatedAt"], Value::Null);
    assert_eq!(channel["seats"][0]["botId"], "main");
    assert_eq!(channel["seats"][0]["role"], "lead");
    let channel_id = channel["id"].as_str().unwrap().to_owned();
    let (_, attention) = api.call(Method::GET, "/api/attention", None).await;
    assert_eq!(attention["summary"]["pendingChannels"], 1, "{attention}");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(tg.sent_messages.lock().unwrap().len(), sent_before);

    // 2. Once active, the lead answers the next message into the group.
    let (status, activated) = api
        .call(
            Method::PATCH,
            &format!("/api/channels/{channel_id}"),
            Some(json!({ "state": "active", "notes": "Be brief." })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{activated}");
    tg.updates.lock().unwrap().extend([
        group_update(3, 11, customer.clone(), "hello from telegram again"),
        // A bot's message is never input.
        group_update(
            4,
            12,
            json!({ "id": 99, "is_bot": true, "username": "other_bot" }),
            "hello from telegram, I am a bot",
        ),
    ]);
    let replies = support::eventually(
        || {
            let tg = tg.clone();
            async move {
                tg.sent_messages
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(chat, _)| *chat == -500)
                    .cloned()
                    .collect::<Vec<_>>()
            }
        },
        |sent| !sent.is_empty(),
    )
    .await;
    assert_eq!(replies, [(-500, "Hello back from Dino".to_owned())]);
    assert_eq!(channels[0]["tools"], "restricted");
    let offered = tools_offered(&llm, "hello from telegram again");
    assert!(!offered.is_empty(), "the channel turn reached the model");
    for tools in &offered {
        assert!(
            tools
                .iter()
                .all(|tool| rushdino_agent::channel_turn::RESTRICTED_TOOLS.contains(&tool.as_str())),
            "a restricted channel turn offered {tools:?}"
        );
        assert!(tools.iter().any(|tool| tool == "channel_send"), "{tools:?}");
    }

    // 3. The turn was untrusted, carried the card, and ran on the channel's own conversation.
    let pool = state.pool();
    let (card, verified, root): (Option<String>, i64, Option<String>) = sqlx::query_as(
        "SELECT channel_card, permission_verified, root_chat_conversation_id FROM agent_messages \
         WHERE from_agent = ?1",
    )
    .bind(format!("channel:{channel_id}"))
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    let card = card.unwrap_or_default();
    assert!(
        card.contains("Telegram") && card.contains("role: customer"),
        "{card}"
    );
    assert!(card.contains("Be brief."), "{card}");
    assert_eq!(verified, 0);
    assert_eq!(
        root.as_deref(),
        Some(format!("channel-{channel_id}").as_str())
    );
    let source: String = sqlx::query_scalar("SELECT source FROM conversations WHERE id = ?1")
        .bind(format!("channel-{channel_id}"))
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(source, "channel");

    // 4. The transcript records both messages in, the held one and the answered one, and the reply out.
    let messages_path = format!("/api/channels/{channel_id}/messages");
    let (_, messages) = support::eventually(
        || api.call(Method::GET, &messages_path, None),
        |(_, body)| {
            body.as_array().is_some_and(|list| {
                list.iter()
                    .any(|m| m["direction"] == "out" && m["state"] == "sent")
            })
        },
    )
    .await;
    let states: Vec<(String, String)> = messages
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["state"] != "skipped")
        .map(|m| {
            (
                m["direction"].as_str().unwrap().to_owned(),
                m["state"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("in".to_owned(), "held".to_owned()),
            ("in".to_owned(), "routed".to_owned()),
            ("out".to_owned(), "sent".to_owned()),
        ],
        "{messages}"
    );
    assert_eq!(messages[0]["senderRole"], "customer");

    // 5. The review routes: what the bots did, what was started there, and who wrote.
    let (status, activity) = api
        .call(
            Method::GET,
            &format!("/api/channels/{channel_id}/activity"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{activity}");
    assert!(
        activity
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "reply"
                && item["botId"] == "main"
                && item["text"] == "replied in the chat"
                && item["failed"] == false),
        "{activity}"
    );
    let (status, tasks) = api
        .call(
            Method::GET,
            &format!("/api/channels/{channel_id}/tasks"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{tasks}");
    assert_eq!(tasks, json!([]));
    let (status, people) = api
        .call(
            Method::GET,
            &format!("/api/channels/{channel_id}/people"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{people}");
    let people: Vec<(String, String, bool, i64)> = people
        .as_array()
        .unwrap()
        .iter()
        .map(|person| {
            (
                person["platformUserId"].as_str().unwrap().to_owned(),
                person["role"].as_str().unwrap().to_owned(),
                person["isOperator"].as_bool().unwrap(),
                person["messageCount"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        people,
        [
            ("777".to_owned(), "operator".to_owned(), true, 0),
            ("55".to_owned(), "customer".to_owned(), false, 2),
        ]
    );
    let (status, _) = api
        .call(Method::GET, "/api/channels/missing/activity", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    assert_eq!(
        tg.sent_messages
            .lock()
            .unwrap()
            .iter()
            .filter(|(chat, _)| *chat == -500)
            .count(),
        1,
        "a reply is sent once"
    );

    // 6. Only `restricted` or `full` is accepted, and full tools reach the next turn.
    let (status, refused) = api
        .call(
            Method::PATCH,
            &format!("/api/channels/{channel_id}"),
            Some(json!({ "tools": "everything" })),
        )
        .await;
    assert!(status.is_client_error(), "{status} {refused}");
    let (status, widened) = api
        .call(
            Method::PATCH,
            &format!("/api/channels/{channel_id}"),
            Some(json!({ "tools": "full" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{widened}");
    assert_eq!(widened["tools"], "full", "{widened}");
    tg.updates.lock().unwrap().push(group_update(
        5,
        13,
        customer.clone(),
        "hello from telegram with full tools",
    ));
    support::eventually(
        || {
            let tg = tg.clone();
            async move {
                tg.sent_messages
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(chat, _)| *chat == -500)
                    .count()
            }
        },
        |sent| *sent >= 2,
    )
    .await;
    let offered = tools_offered(&llm, "hello from telegram with full tools");
    assert!(
        offered
            .iter()
            .any(|tools| tools.iter().any(|tool| tool == "bash")),
        "a channel with full tools offers the shell: {offered:?}"
    );
}

#[tokio::test]
async fn a_teammate_answers_a_channel_on_its_own_lane() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server, llm) = start_env(home.path()).await;
    let (status, body) = api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({
                "name": "sales",
                "description": "Answers customers",
                "systemPrompt": "You are Sales.",
                "inboxEnabled": true,
                "create": true,
            })),
        )
        .await;
    assert!(status.is_success(), "{status} {body}");
    let (status, connected) = api
        .call(
            Method::PUT,
            "/api/agents/sales/telegram",
            Some(json!({ "botToken": VALID_TOKEN })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");

    let customer = json!({ "id": 56, "is_bot": false, "username": "binh", "first_name": "Binh" });
    tg.updates
        .lock()
        .unwrap()
        .push(group_update(1, 20, customer.clone(), "first message"));
    let (_, channels) = support::eventually(
        || api.call(Method::GET, "/api/channels", None),
        // The channel row is written just before its seat, so wait for the seat too.
        |(_, body)| {
            body.as_array()
                .and_then(|list| list.first())
                .is_some_and(|channel| channel["seats"].as_array().is_some_and(|s| !s.is_empty()))
        },
    )
    .await;
    let channel_id = channels[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(channels[0]["seats"][0]["botId"], "sales");
    api.call(
        Method::PATCH,
        &format!("/api/channels/{channel_id}"),
        Some(json!({ "state": "active" })),
    )
    .await;
    tg.updates
        .lock()
        .unwrap()
        .push(group_update(2, 21, customer, "hello from telegram, sales?"));
    let replies = support::eventually(
        || {
            let tg = tg.clone();
            async move {
                tg.sent_messages
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(chat, _)| *chat == -500)
                    .map(|(_, text)| text.clone())
                    .collect::<Vec<_>>()
            }
        },
        |sent| !sent.is_empty(),
    )
    .await;
    assert_eq!(replies, ["Hello back from Dino"]);
    let offered = tools_offered(&llm, "hello from telegram, sales?");
    assert!(
        !offered.is_empty(),
        "the teammate's channel turn reached the model"
    );
    for tools in &offered {
        assert!(
            !tools.iter().any(|tool| tool == "bash" || tool == "read"),
            "a teammate's turn for a restricted channel offered {tools:?}"
        );
    }
    let lane: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)")
        .bind(format!("inbox-sales@channel-{channel_id}"))
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    assert!(lane, "the teammate works on its own lane for the channel");
}
