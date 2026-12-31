use std::{collections::VecDeque, path::Path, sync::Arc};

use axum::{http::StatusCode, routing::get, Router};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{
    self,
    signed::Signed,
    telegram::{
        group_membership_update, group_update, pair_dm, push_dm, tools_offered, MockTelegramState,
        SECOND_TOKEN, VALID_TOKEN,
    },
};

#[path = "telegram_cards.rs"]
mod cards;
#[path = "telegram_experience.rs"]
mod experience;
#[path = "telegram_features.rs"]
mod features;

const SECRET: &str = "telegram-it-operator-secret";
const BAD_TOKEN: &str = "111222:REJECTED_SECRET_TOKEN_99999";

async fn start_env(
    home: &Path,
) -> (
    Signed,
    rushdino_server::AppState,
    Arc<MockTelegramState>,
    support::signed::OwnedServer,
    support::signed::OwnedServer,
    support::signed::OwnedServer,
) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let (llm_handle, llm_server) = support::tool_llm::serve_llm().await;
    *llm_handle.responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        let text = support::text_of(last);
        // Peer prompts append task logs. Answer the current prompt, even when a
        // previous question is quoted later in those logs.
        let prompt = support::tool_llm::strip_sent_header(&text).lines().next()?;
        if last["role"] == "tool" {
            Some("done".to_owned())
        } else if prompt.contains("\"history\"") {
            None
        } else if prompt == "cedar DM question" {
            Some("cedar DM answer".to_owned())
        } else if prompt == "cedar desktop question" {
            Some("cedar desktop answer".to_owned())
        } else if text.contains("ê hello mọi người") {
            let all = body["messages"].to_string();
            if text.contains("seat: lead") {
                Some(
                    if all.contains("When someone greets the group, greet them back") {
                        "Chào mọi người!"
                    } else {
                        "[NO_REPLY]"
                    }
                    .to_owned(),
                )
            } else {
                let saw_main_greet = body["messages"].as_array()?.iter().any(|message| {
                    support::text_of(message).lines().any(|line| {
                        serde_json::from_str::<Vec<Value>>(line).is_ok_and(|entries| {
                            entries.iter().any(|entry| {
                                entry["direction"] == "out" && entry["text"] == "Chào mọi người!"
                            })
                        })
                    })
                });
                Some(
                    if saw_main_greet {
                        "Chào Dino! Sales cũng có mặt đây."
                    } else {
                        "Chào mọi người, Sales đây!"
                    }
                    .to_owned(),
                )
            }
        } else if text.contains("mango useful follow-up") && text.contains("seat: member") {
            Some("[NO_REPLY]".to_owned())
        } else if text.contains("mango useful follow-up") {
            let has_discussion = body["messages"].as_array()?.iter().any(|message| {
                support::text_of(message).lines().any(|line| {
                    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(line) else {
                        return false;
                    };
                    entries.iter().any(|entry| {
                        entry["speaker"] == "Anna"
                            && entry["text"]
                                .as_str()
                                .is_some_and(|text| text.contains("a full rollout risks outages"))
                    }) && entries.iter().any(|entry| {
                        entry["direction"] == "out"
                            && entry["text"] == "A staged rollout limits the risk."
                    })
                })
            });
            Some(
                if has_discussion {
                    "I favor a pilot. What failure rate would make us roll it back?"
                } else {
                    "I need the earlier discussion."
                }
                .to_owned(),
            )
        } else if text.contains("mango quiet aside") {
            Some("[NO_REPLY]".to_owned())
        } else if text.contains("mango peer question") {
            Some("A staged rollout limits the risk.".to_owned())
        } else if text.contains("hello from telegram") {
            Some(if text.contains("seat: member") && text.contains("Attention: ambient conversation") { "[NO_REPLY]" } else { "Hello back from Dino" }.to_owned())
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
    let (tg_state, tg_server) = support::telegram::serve(llm_handle).await;
    state.set_telegram_api_base_for_tests(&tg_server.base).await;

    let server = support::signed::OwnedServer::start(app).await;
    let api = Signed::new(server.base.clone(), SECRET);
    (api, state, tg_state, server, llm_server, tg_server)
}

#[tokio::test]
async fn per_bot_telegram_connects_pairs_private_dm_and_routes_messages() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;

    // 1. Rejected token returns 400 without leaking the raw secret token.
    let (status, bad_res) = api
        .call(
            Method::PUT,
            "/api/bots/main/telegram",
            Some(json!({ "botToken": BAD_TOKEN })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_res}");
    assert!(!bad_res.to_string().contains(BAD_TOKEN));

    // 2. Valid token verifies via getMe, stores token only in credentials.toml, masks on GET /api/credentials, and issues a pairing code.
    let (status, connected) = api
        .call(
            Method::PUT,
            "/api/bots/main/telegram",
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

    let main_bot_id = rushdino_common::bot_identity::main_id(state.pool().as_ref())
        .await
        .unwrap();
    let saved_creds =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).expect("creds");
    assert_eq!(
        saved_creds
            .telegram_bot_tokens
            .get(&main_bot_id)
            .map(String::as_str),
        Some(VALID_TOKEN)
    );
    let (cred_status, cred_json) = api.call(Method::GET, "/api/credentials", None).await;
    assert_eq!(cred_status, StatusCode::OK);
    assert_eq!(
        cred_json["telegram_bot_tokens"][main_bot_id.as_str()],
        "***"
    );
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
                    "SELECT last_update_id FROM bot_telegram_connections WHERE agent_id = (SELECT id FROM bots WHERE is_main=1)",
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
        || api.call(Method::GET, "/api/bots/main/telegram", None),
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
        .call(Method::DELETE, "/api/bots/main/telegram", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disconnected["state"], "disconnected");
    assert_eq!(disconnected["tokenConfigured"], false);
    let reloaded =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).expect("creds");
    assert!(!reloaded.telegram_bot_tokens.contains_key(&main_bot_id));
}

#[tokio::test]
async fn enabling_imported_telegram_keeps_the_chat_and_update_cursor() {
    let home = tempfile::tempdir().unwrap();
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    let path = "/api/bots/main/telegram";
    pair_dm(&api, &tg, "main", 10, 777).await;
    sqlx::query(
        "UPDATE bot_telegram_connections SET enabled = 0, state = 'disconnected',
         last_update_id = 50 WHERE agent_id = (SELECT id FROM bots WHERE is_main=1)",
    )
    .execute(state.pool().as_ref())
    .await
    .unwrap();
    let (_, before) = api.call(Method::GET, path, None).await;
    assert_eq!(before["connected"], false);
    assert_eq!(before["tokenConfigured"], true);

    let (code, after) = api.call(Method::PUT, path, Some(json!({}))).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(after["connected"], true);
    assert_eq!(after["allowedChatId"], 777);
    assert!(after["pairingCode"].is_null());
    let cursor: i64 = sqlx::query_scalar(
        "SELECT last_update_id FROM bot_telegram_connections WHERE agent_id = (SELECT id FROM bots WHERE is_main=1)",
    )
    .fetch_one(state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(cursor, 50);
    exchange(&tg, 51, 777, "hello from telegram", "Hello back from Dino").await;
}

async fn exchange(tg: &MockTelegramState, update: i64, chat: i64, text: &str, expected: &str) {
    let start = tg.sent_messages.lock().unwrap().len();
    push_dm(tg, update, chat, text);
    let matched = support::eventually(
        || async {
            tg.sent_messages.lock().unwrap()[start..]
                .iter()
                .any(|(recipient, reply)| *recipient == chat && reply == expected)
        },
        |matched| *matched,
    )
    .await;
    assert!(
        matched,
        "expected {expected:?}, sent {:?}",
        tg.sent_messages.lock().unwrap()
    );
}

// Return the actual provider input for this turn, not a reply synthesized from it.
async fn provider_request(tg: &MockTelegramState, marker: &str, tool_result: bool) -> Value {
    support::eventually(
        || async {
            tg.requests
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|request| {
                    let Some(messages) = request["messages"].as_array() else {
                        return false;
                    };
                    messages
                        .iter()
                        .rev()
                        .find(|m| m["role"] == "user")
                        .is_some_and(|m| support::text_of(m).contains(marker))
                        && (!tool_result || messages.last().is_some_and(|m| m["role"] == "tool"))
                })
                .cloned()
        },
        |request| request.is_some(),
    )
    .await
    .unwrap_or_else(|| {
        let requests = tg.requests.lock().unwrap();
        let endings: Vec<_> = requests
            .iter()
            .filter_map(|r| {
                let last = r["messages"].as_array()?.last()?;
                Some((
                    &last["role"],
                    support::text_of(last).chars().take(120).collect::<String>(),
                ))
            })
            .collect();
        panic!("missing {marker:?} (tool result {tool_result}), recorded endings: {endings:?}");
    })
}

async fn desktop_turn(api: &Signed, state: &rushdino_server::AppState, bot: &str, message: &str) {
    if bot == "main" {
        let (status, run) = api
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({
                    "conversationId": "desktop", "message": message
                })),
            )
            .await;
        assert!(status.is_success(), "{run}");
        let done = api
            .get(&format!(
                "/api/runs/{}/wait?timeoutMs=30000&requireTerminal=true",
                run["id"].as_str().unwrap()
            ))
            .await;
        assert_eq!(done["state"], "completed", "{done}");
    } else {
        let (status, assignment) = api
            .call(
                Method::POST,
                &format!("/api/bots/{bot}/messages"),
                Some(json!({"message": message})),
            )
            .await;
        assert!(status.is_success(), "{assignment}");
        let id = assignment["messageId"].as_str().unwrap().to_owned();
        let finished = support::eventually(|| async {
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM bot_messages WHERE reply_to_message_id=?1 AND to_agent='operator')")
                .bind(&id).fetch_one(state.pool().as_ref()).await.unwrap()
        }, |finished| *finished).await;
        assert!(finished, "peer desktop assignment did not finish");
    }
}

fn assert_request_contains(request: &Value, included: &[&str], excluded: &[&str]) {
    // Compare multiline Markdown with decoded message text. JSON escapes newlines.
    let text = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(support::text_of)
        .collect::<Vec<_>>()
        .join("\n");
    for marker in included {
        assert!(text.contains(marker), "missing {marker}: {text}");
    }
    for marker in excluded {
        assert!(!text.contains(marker), "unexpected {marker}: {text}");
    }
}

#[tokio::test]
async fn paired_dm_renders_table_at_delivery_only() {
    const TABLE: &str = "| Tên | Số lượng |\n|---|---:|\n| Mận | 3 |\n| Đào | 5 |";
    let home = tempfile::tempdir().unwrap();
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    *tg.responder.lock().unwrap() = Some(Arc::new(|_| Some(TABLE.into())));
    exchange(
        &tg,
        2,
        777,
        "Thống kê trái cây",
        "Tên: Mận\nSố lượng: 3\n\nTên: Đào\nSố lượng: 5",
    )
    .await;
    let stored: String = sqlx::query_scalar(
        "SELECT content FROM messages WHERE conversation_id LIKE 'telegram-dm:' || (SELECT id FROM bots WHERE is_main=1) || ':%:777' AND role='assistant' ORDER BY created_at DESC LIMIT 1"
    ).fetch_one(state.pool().as_ref()).await.unwrap();
    assert_eq!(stored, TABLE);
}

#[tokio::test]
async fn paired_dm_pins_explicit_facts_for_the_same_bot_on_home() {
    const FACT: &str = "Nhớ giúp mình tên dự án là Hạt Dẻ.";
    const FORWARD: &str = "Nhớ giúp mình tên dự án là Mận.";
    for bot in ["main", "sales"] {
        let home = tempfile::tempdir().unwrap();
        let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
        if bot != "main" {
            let (status, body) = api
                .call(
                    Method::POST,
                    "/api/bots",
                    Some(json!({
                        "name": bot, "description":"Sales", "systemPrompt":"You are Sales.",
                        "inboxEnabled":true, "create":true, "greet":false
                    })),
                )
                .await;
            assert!(status.is_success(), "{body}");
        }
        pair_dm(&api, &tg, bot, 1, 777).await;
        *tg.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
            let last = body["messages"].as_array()?.last()?;
            if last["role"] != "user" {
                return None;
            }
            let text = support::text_of(last);
            let fact = [FACT, FORWARD].into_iter().find(|s| text.contains(s))?;
            let id = text.split_once(" | request ")?.1.split_once(']')?.0;
            Some(
                json!({"tool":"memory","args":{"action":"save","kind":"instruction",
                "content":fact, "attribute":"project name","source_message_id":id}}),
            )
        }));
        exchange(&tg, 2, 777, FACT, "done").await;
        let saved = provider_request(&tg, FACT, true).await;
        let tools = saved["tools"].to_string();
        assert!(
            tools.contains("source_message_id")
                && tools.contains("always_apply")
                && tools.contains("requested facts")
        );
        assert!(!saved["messages"][0]
            .to_string()
            .contains("remember_instruction"));
        tg.updates.lock().unwrap().push(json!({"update_id":3,"message":{
            "message_id":3,"chat":{"id":777,"type":"private"},"from":{"id":777,"is_bot":false},
            "forward_origin":{"type":"hidden_user","sender_user_name":"Other","date":1},"text":FORWARD
        }}));
        let rejected = provider_request(&tg, FORWARD, true).await;
        assert_request_contains(&rejected, &["unquoted verbatim excerpt"], &[]);
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT text,source_bot_id,conversation_id FROM pinned_instructions")
                .fetch_all(state.pool().as_ref())
                .await
                .unwrap();
        assert_eq!(rows.len(), 1, "{bot}: {rows:?}");
        assert_eq!(rows[0].0, FACT);
        let bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), bot)
            .await
            .unwrap();
        assert_eq!(rows[0].1, bot_id);
        assert!(rows[0].2.starts_with(&format!("telegram-dm:{bot_id}:")));
        desktop_turn(&api, &state, bot, "explain rainbows").await;
        let unrelated = provider_request(&tg, "explain rainbows", false).await;
        assert_request_contains(&unrelated, &[], &[FACT, FORWARD]);

        desktop_turn(&api, &state, bot, "check project name").await;
        let request = provider_request(&tg, "check project name", false).await;
        assert_request_contains(&request, &[FACT], &[FORWARD]);
        // A topical DM fact belongs in transient context, never the stable prefix.
        let messages = request["messages"].as_array().unwrap();
        let matches: Vec<_> = messages
            .iter()
            .filter(|m| support::text_of(m).contains(FACT))
            .collect();
        assert_eq!(matches.len(), 1, "{bot}");
        assert_eq!(matches[0]["role"], "user", "{bot}");
    }
}

#[tokio::test]
async fn paired_operator_history_crosses_surfaces_only_on_explicit_lookup() {
    for bot in ["main", "sales"] {
        let home = tempfile::tempdir().expect("home");
        let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
        if bot != "main" {
            let (status, body) = api
                .call(
                    Method::POST,
                    "/api/bots",
                    Some(json!({
                        "name": bot, "description": "Sales", "systemPrompt": "You are Sales.",
                        "inboxEnabled": true, "create": true, "greet": false
                    })),
                )
                .await;
            assert!(status.is_success(), "{status} {body}");
        }
        // Neither paired surface may read another bot's private or channel chat.
        for (id, source, content) in [
            (
                "desktop-peer:other",
                "desktop_peer",
                "cedar other bot secret",
            ),
            (
                "channel-external",
                "channel",
                "cedar external channel secret",
            ),
        ] {
            sqlx::query("INSERT INTO conversations(id,title,kind,owner_id,source,created_at,updated_at) VALUES (?1,?1,'user','local',?2,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
                .bind(id).bind(source).execute(state.pool().as_ref()).await.unwrap();
            sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES (?1,?1,'user',?2,'2026-01-01T00:00:00Z')")
                .bind(id).bind(content).execute(state.pool().as_ref()).await.unwrap();
        }
        desktop_turn(&api, &state, bot, "cedar desktop question").await;
        pair_dm(&api, &tg, bot, 1, 777).await;
        tg.requests.lock().unwrap().clear();
        exchange(&tg, 2, 777, "cedar DM question", "cedar DM answer").await;
        let dm_request = provider_request(&tg, "cedar DM question", false).await;
        assert_request_contains(
            &dm_request,
            &[
                "# Environment",
                rushdino_agent::reply_surface::TELEGRAM_DM_HINT,
            ],
            &[
                rushdino_agent::reply_surface::WIDE_CHAT_HINT,
                "cedar desktop question",
                "cedar desktop answer",
                "cedar other bot secret",
                "cedar external channel secret",
            ],
        );

        if bot == "sales" {
            // Paired DMs go straight to the bot, never through team activity.
            for path in [
                "/api/team-activity?agent=sales",
                "/api/team-activity?agent=sales&excludeRootSource=telegram_dm",
            ] {
                let (status, activity) = api.call(Method::GET, path, None).await;
                assert_eq!(status, StatusCode::OK, "{activity}");
                let items = activity["items"].as_array().unwrap();
                for text in ["cedar DM question", "cedar DM answer"] {
                    assert!(
                        !items.iter().any(|item| item["content"] == text),
                        "{activity}"
                    );
                }
            }
        }
        tg.requests.lock().unwrap().clear();
        desktop_turn(&api, &state, bot, "cedar desktop followup").await;
        let desktop_request = provider_request(&tg, "cedar desktop followup", false).await;
        assert_request_contains(
            &desktop_request,
            &[
                "# Environment",
                rushdino_agent::reply_surface::WIDE_CHAT_HINT,
            ],
            &[
                rushdino_agent::reply_surface::TELEGRAM_DM_HINT,
                "cedar DM question",
                "cedar DM answer",
                "cedar other bot secret",
                "cedar external channel secret",
            ],
        );

        let search =
            json!({"tool":"history", "args":{"action":"search", "query":"cedar"}}).to_string();
        tg.requests.lock().unwrap().clear();
        desktop_turn(&api, &state, bot, &search).await;
        let desktop_result = provider_request(&tg, "cedar", true).await;
        tg.requests.lock().unwrap().clear();
        exchange(&tg, 3, 777, &search, "done").await;
        let dm_result = provider_request(&tg, "cedar", true).await;
        for result in [dm_result, desktop_result] {
            let result = result["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .to_string();
            for marker in [
                "cedar desktop question",
                "cedar desktop answer",
                "cedar DM question",
                "cedar DM answer",
            ] {
                assert!(result.contains(marker), "missing {marker}: {result}");
            }

            for marker in ["cedar other bot secret", "cedar external channel secret"] {
                assert!(!result.contains(marker), "unexpected {marker}: {result}");
            }
        }

        let (status, _) = api
            .call(Method::DELETE, &format!("/api/bots/{bot}/telegram"), None)
            .await;
        assert_eq!(status, StatusCode::OK);
        tg.updates.lock().unwrap().clear();
        pair_dm(&api, &tg, bot, 4, 888).await;
        tg.requests.lock().unwrap().clear();
        exchange(&tg, 5, 888, "new operator followup", "done").await;
        let fresh = provider_request(&tg, "new operator followup", false).await;
        assert_request_contains(
            &fresh,
            &[rushdino_agent::reply_surface::TELEGRAM_DM_HINT],
            &[
                "cedar desktop question",
                "cedar DM question",
                "cedar DM answer",
                rushdino_agent::reply_surface::WIDE_CHAT_HINT,
            ],
        );

        let roots: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM conversations WHERE source='telegram_dm'")
                .fetch_one(state.pool().as_ref())
                .await
                .unwrap();
        assert_eq!(roots, 2);
        let bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), bot)
            .await
            .unwrap();
        let desktop_root = if bot == "main" {
            "desktop".to_owned()
        } else {
            format!("desktop-peer:{bot_id}")
        };
        let dm_root: String = sqlx::query_scalar(
            "SELECT id FROM conversations WHERE source='telegram_dm' AND id LIKE ?1",
        )
        .bind(format!("telegram-dm:{bot_id}:%:777"))
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
        // Only exact authored user and final assistant messages count here; a
        // tool-result row may quote the other transcript without copying it.
        for (root, own, other) in [
            (
                &desktop_root,
                ["cedar desktop question", "cedar desktop answer"],
                ["cedar DM question", "cedar DM answer"],
            ),
            (
                &dm_root,
                ["cedar DM question", "cedar DM answer"],
                ["cedar desktop question", "cedar desktop answer"],
            ),
        ] {
            let authored: Vec<String> = sqlx::query_scalar(
                "SELECT content FROM messages WHERE conversation_id=?1 AND role IN ('user','assistant')",
            ).bind(root).fetch_all(state.pool().as_ref()).await.unwrap();
            for content in own {
                assert!(
                    authored.iter().any(|message| message == content),
                    "missing {content} in {root}: {authored:?}"
                );
            }
            for content in other {
                assert!(
                    !authored.iter().any(|message| message == content),
                    "copied {content} into {root}: {authored:?}"
                );
            }
        }
    }
}

fn current_channel_message(message: &Value) -> Option<String> {
    let text = support::text_of(message);
    let (_, body) = text.split_once("## Message\n")?;
    Some(
        body.split_once("\n\n")
            .map_or(body, |(body, _)| body)
            .to_owned(),
    )
}

#[tokio::test]
async fn a_group_waits_for_review_then_the_lead_bot_answers_it_with_its_own_account() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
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
    assert!(channel.get("summary").is_none(), "{channel}");
    assert_eq!(
        channel["seats"][0]["botId"],
        rushdino_common::bot_identity::main_id(state.pool().as_ref())
            .await
            .unwrap()
    );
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
    assert!(channels[0].get("tools").is_none(), "{channels}");
    let offered = tools_offered(&tg, "hello from telegram again");
    assert!(!offered.is_empty(), "the channel turn reached the model");
    for tools in &offered {
        for expected in [
            "channel_send",
            "read",
            "history",
            "memory",
            "web_search",
            "generate_image",
        ] {
            assert!(
                tools.iter().any(|tool| tool == expected),
                "missing {expected}: {tools:?}"
            );
        }
        for hidden in [
            "bash",
            "skills",
            "routines",
            "space",
            "channel_profile",
            "channel_roles",
            "manage_bots",
            "browser_user",
            "computer_use",
        ] {
            assert!(
                !tools.iter().any(|tool| tool == hidden),
                "unexpected {hidden}: {tools:?}"
            );
        }
    }

    // 3. The turn was untrusted, carried the card, and ran on the channel's own conversation.
    let pool = state.pool();
    let (card, verified, root): (Option<String>, i64, Option<String>) = sqlx::query_as(
        "SELECT channel_card, permission_verified, root_chat_conversation_id FROM bot_messages \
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

    // 5. The review routes: the chat's memory (empty until a bot writes), what was started
    // there, and who wrote.
    let (status, memory) = api
        .call(
            Method::GET,
            &format!("/api/channels/{channel_id}/memory"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{memory}");
    assert_eq!(memory["items"], json!([]), "{memory}");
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
        .call(Method::GET, "/api/channels/missing/memory", None)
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

    // The removed per-channel tools setting is no longer accepted.
    let (status, refused) = api
        .call(
            Method::PATCH,
            &format!("/api/channels/{channel_id}"),
            Some(json!({ "tools": "full" })),
        )
        .await;
    assert!(status.is_client_error(), "{status} {refused}");
    let (status, updated) = api
        .call(
            Method::PATCH,
            &format!("/api/channels/{channel_id}"),
            Some(json!({"notes": "Still brief.", "tools": "full"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert!(updated.get("tools").is_none(), "{updated}");
}

#[tokio::test]
async fn a_teammate_answers_a_channel_on_its_own_lane() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    let (status, body) = api
        .call(
            Method::POST,
            "/api/bots",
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
            "/api/bots/sales/telegram",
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
    assert_eq!(
        channels[0]["seats"][0]["botId"],
        rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
            .await
            .unwrap()
    );
    api.call(
        Method::PATCH,
        &format!("/api/channels/{channel_id}"),
        Some(json!({ "state": "active" })),
    )
    .await;
    const QUESTION: &str = "Sales, where can I read the update?";
    *tg.responder.lock().unwrap() = Some(Arc::new(|body| {
        let message = current_channel_message(body["messages"].as_array()?.last()?)?;
        (message == QUESTION).then(|| "See the [release notes](https://example.org/notes).".into())
    }));
    tg.updates
        .lock()
        .unwrap()
        .push(group_update(2, 21, customer, QUESTION));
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
    assert_eq!(
        replies,
        ["See the release notes (https://example.org/notes)."]
    );
    let offered = tools_offered(&tg, QUESTION);
    assert!(
        !offered.is_empty(),
        "the teammate's channel turn reached the model"
    );
    for tools in &offered {
        assert!(
            tools.iter().any(|tool| tool == "channel_send")
                && tools.iter().any(|tool| tool == "read")
                && !tools
                    .iter()
                    .any(|tool| matches!(tool.as_str(), "bash" | "manage_bots" | "space")),
            "unexpected teammate catalog: {tools:?}"
        );
    }
    {
        let requests = tg.requests.lock().unwrap();
        let read = requests
            .iter()
            .filter(|r| r["messages"].to_string().contains(QUESTION))
            .flat_map(|r| r["tools"].as_array().into_iter().flatten())
            .find(|t| t["function"]["name"] == "read")
            .expect("attachment reader");
        let fields = &read["function"]["parameters"]["properties"];
        assert!(fields["path"]["description"]
            .as_str()
            .unwrap()
            .contains("rushdino://source/"));
        assert!(fields.get("limit").is_none());
    }
    let lane: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)")
        .bind(format!(
            "inbox-{}@channel-{channel_id}",
            rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
                .await
                .unwrap()
        ))
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    assert!(lane, "the teammate works on its own lane for the channel");
}

#[tokio::test]
async fn main_channel_final_send_user_preserves_link_without_duplicate_reply() {
    const QUESTION: &str = "Where are the release notes?";
    const MARKDOWN: &str = "See the [release notes](https://example.org/notes).";
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.updates.lock().unwrap().push(group_membership_update(
        2,
        json!({"status": "left"}),
        json!({"status": "member"}),
    ));
    wait_for_telegram_cursor(&state, "main", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels[0]["state"], "active", "{channels}");
    let channel = channels[0]["id"].as_str().unwrap().to_owned();

    *tg.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        (last["role"] == "user" && current_channel_message(last)? == QUESTION)
            .then(|| json!({"tool": "send_user", "args": {"text": MARKDOWN, "final": true}}))
    }));
    let human = json!({"id": 55, "is_bot": false, "first_name": "Anna"});
    tg.updates
        .lock()
        .unwrap()
        .push(group_update(3, 100, human, QUESTION));

    // Wait for both the notification and the run's final reply to settle before
    // counting platform posts, so a late duplicate cannot escape the assertion.
    let outgoing = support::eventually(
        || async {
            sqlx::query_as::<_, (String, String)>(
                "SELECT source_ref, state FROM channel_messages WHERE channel_id=?1 AND direction='out' ORDER BY source_ref",
            )
            .bind(&channel)
            .fetch_all(state.pool().as_ref())
            .await
            .unwrap()
        },
        |rows| rows.len() == 2 && rows.iter().all(|(_, state)| state == "sent" || state == "skipped"),
    )
    .await;
    assert_eq!(outgoing.len(), 2, "{outgoing:?}");
    assert!(
        outgoing
            .iter()
            .any(|(source, state)| source.starts_with("notification:") && state == "sent"),
        "{outgoing:?}"
    );
    assert!(
        outgoing
            .iter()
            .any(|(source, state)| source.starts_with("agent_message:") && state == "skipped"),
        "{outgoing:?}"
    );
    let posts: Vec<_> = tg
        .sent_messages
        .lock()
        .unwrap()
        .iter()
        .filter(|(chat, _)| *chat == -500)
        .cloned()
        .collect();
    assert_eq!(
        posts,
        [(
            -500,
            "See the release notes (https://example.org/notes).".to_owned()
        )]
    );
}

async fn wait_for_telegram_cursor(state: &rushdino_server::AppState, bot: &str, update_id: i64) {
    let bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), bot)
        .await
        .unwrap();
    let cursor = support::eventually(
        || async {
            sqlx::query_scalar::<_, i64>(
                "SELECT last_update_id FROM bot_telegram_connections WHERE agent_id = ?1",
            )
            .bind(&bot_id)
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap()
        },
        |cursor| *cursor >= update_id,
    )
    .await;
    assert!(
        cursor >= update_id,
        "poller did not process update {update_id}"
    );
}

#[tokio::test]
async fn operator_added_group_activates_and_preserves_channel_history() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    tg.requests.lock().unwrap().clear();
    let sent_before = tg.sent_messages.lock().unwrap().len();

    // Joining must discover a group even if Telegram has delivered no text.
    tg.updates.lock().unwrap().push(group_membership_update(
        2,
        json!({"status": "left"}),
        json!({"status": "member"}),
    ));
    wait_for_telegram_cursor(&state, "main", 2).await;
    let (status, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(status, StatusCode::OK, "{channels}");
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    let channel = &channels[0];
    assert_eq!(channel["title"], "VIP customers");
    assert_eq!(channel["state"], "active");
    assert_eq!(channel["kind"], "group");
    assert_eq!(channel["heldCount"], 0);
    assert_eq!(channel["seats"].as_array().unwrap().len(), 1);
    assert_eq!(
        channel["seats"][0]["botId"],
        rushdino_common::bot_identity::main_id(state.pool().as_ref())
            .await
            .unwrap()
    );
    assert_eq!(channel["seats"][0]["role"], "lead");
    let id = channel["id"].as_str().unwrap().to_owned();
    let messages_path = format!("/api/channels/{id}/messages");
    let (_, messages) = api.call(Method::GET, &messages_path, None).await;
    assert_eq!(messages, json!([]));
    assert!(tg.requests.lock().unwrap().is_empty());
    assert_eq!(tg.sent_messages.lock().unwrap().len(), sent_before);

    // A restricted member who is still in the chat retains its seat.
    tg.updates.lock().unwrap().push(group_membership_update(
        3,
        json!({"status": "member"}),
        json!({"status": "restricted", "is_member": true}),
    ));
    wait_for_telegram_cursor(&state, "main", 3).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(
        channels[0]["seats"].as_array().unwrap().len(),
        1,
        "{channels}"
    );

    let (status, body) = api
        .call(
            Method::PATCH,
            &format!("/api/channels/{id}"),
            Some(json!({"notes": "Remember this customer"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let customer = json!({"id": 55, "is_bot": false, "username": "anna", "first_name": "Anna"});
    tg.updates
        .lock()
        .unwrap()
        .push(group_update(4, 10, customer.clone(), "hello from telegram"));
    let replies = support::eventually(
        || async {
            tg.sent_messages
                .lock()
                .unwrap()
                .iter()
                .filter(|(chat, _)| *chat == -500)
                .cloned()
                .collect::<Vec<_>>()
        },
        |replies| !replies.is_empty(),
    )
    .await;
    assert_eq!(replies, [(-500, "Hello back from Dino".to_owned())]);
    let (_, messages_before) = support::eventually(
        || api.call(Method::GET, &messages_path, None),
        |(_, messages)| {
            messages
                .as_array()
                .is_some_and(|items| items.iter().any(|m| m["state"] == "sent"))
        },
    )
    .await;
    assert_eq!(
        messages_before.as_array().unwrap().len(),
        2,
        "{messages_before}"
    );

    // A restricted bot no longer in the group hides the group, not its history.
    tg.updates.lock().unwrap().push(group_membership_update(
        5,
        json!({"status": "restricted", "is_member": true}),
        json!({"status": "restricted", "is_member": false}),
    ));
    wait_for_telegram_cursor(&state, "main", 5).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels, json!([]));
    let channel_path = format!("/api/channels/{id}");
    let (status, _) = api.call(Method::GET, &channel_path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = api
        .call(
            Method::PATCH,
            &channel_path,
            Some(json!({"notes": "changed"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, messages_after) = api.call(Method::GET, &messages_path, None).await;
    assert_eq!(messages_after, messages_before);

    // Rejoining restores the lead on the same channel and routes normally.
    tg.updates.lock().unwrap().push(group_membership_update(
        6,
        json!({"status": "left"}),
        json!({"status": "administrator"}),
    ));
    wait_for_telegram_cursor(&state, "main", 6).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["id"], id);
    assert_eq!(channels[0]["state"], "active");
    assert_eq!(channels[0]["notes"], "Remember this customer");
    assert_eq!(channels[0]["seats"].as_array().unwrap().len(), 1);
    assert_eq!(channels[0]["seats"][0]["role"], "lead");
    let (status, detail) = api.call(Method::GET, &channel_path, None).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["id"], id);
    assert_eq!(detail["state"], "active");
    assert_eq!(detail["notes"], "Remember this customer");
    let (_, messages_on_rejoin) = api.call(Method::GET, &messages_path, None).await;
    assert_eq!(messages_on_rejoin, messages_before);
    tg.updates
        .lock()
        .unwrap()
        .push(group_update(7, 11, customer, "hello from telegram again"));
    let replies = support::eventually(
        || async {
            tg.sent_messages
                .lock()
                .unwrap()
                .iter()
                .filter(|(chat, _)| *chat == -500)
                .cloned()
                .collect::<Vec<_>>()
        },
        |replies| replies.len() >= 2,
    )
    .await;
    assert_eq!(
        replies,
        [
            (-500, "Hello back from Dino".to_owned()),
            (-500, "Hello back from Dino".to_owned())
        ]
    );
    support::eventually(
        || api.call(Method::GET, &messages_path, None),
        |(_, messages)| {
            messages
                .as_array()
                .is_some_and(|items| items.iter().filter(|m| m["state"] == "sent").count() == 2)
        },
    )
    .await;

    // Explicit review choices survive both duplicate membership updates and a rejoin.
    for (review_state, update) in [("paused", 8), ("blocked", 11)] {
        let (status, body) = api
            .call(
                Method::PATCH,
                &channel_path,
                Some(json!({"state": review_state})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for (offset, old, new) in [
            (0, "member", "member"),
            (1, "member", "left"),
            (2, "left", "member"),
        ] {
            tg.updates.lock().unwrap().push(group_membership_update(
                update + offset,
                json!({"status": old}),
                json!({"status": new}),
            ));
        }
        wait_for_telegram_cursor(&state, "main", update + 2).await;
        let (status, detail) = api.call(Method::GET, &channel_path, None).await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["state"], review_state, "{detail}");
        assert_eq!(detail["notes"], "Remember this customer");
        let (_, messages) = api.call(Method::GET, &messages_path, None).await;
        assert_eq!(messages.as_array().unwrap().len(), 4, "{messages}");
        assert_eq!(
            tg.sent_messages
                .lock()
                .unwrap()
                .iter()
                .filter(|(chat, _)| *chat == -500)
                .count(),
            2,
            "membership changes must not replay messages"
        );
    }
}

#[tokio::test]
async fn outsider_added_group_is_not_activated_by_operator_promotion() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    let mut joined =
        group_membership_update(2, json!({"status": "left"}), json!({"status": "member"}));
    joined["my_chat_member"]["from"]["id"] = json!(888);
    tg.updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "main", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["state"], "pending", "{channels}");
    let id = channels[0]["id"].as_str().unwrap().to_owned();

    tg.updates.lock().unwrap().push(group_membership_update(
        3,
        json!({"status": "member"}),
        json!({"status": "administrator"}),
    ));
    wait_for_telegram_cursor(&state, "main", 3).await;
    let (_, channel) = api
        .call(Method::GET, &format!("/api/channels/{id}"), None)
        .await;
    assert_eq!(channel["state"], "pending", "{channel}");
}

#[tokio::test]
async fn reconnect_rechecks_known_group_after_missed_membership_update() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    let basic_group_update = |id, old_status| {
        let mut update = group_membership_update(
            id,
            json!({"status": old_status}),
            json!({"status": "member"}),
        );
        update["my_chat_member"]["chat"]["type"] = json!("group");
        update
    };
    tg.updates
        .lock()
        .unwrap()
        .push(basic_group_update(2, "left"));
    wait_for_telegram_cursor(&state, "main", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["state"], "active", "{channels}");
    let id = channels[0]["id"].as_str().unwrap().to_owned();

    // A temporary Telegram failure must not be treated as proof of departure.
    let (status, response) = api
        .call(
            Method::PUT,
            "/api/bots/main/telegram",
            Some(json!({"botToken": VALID_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    tg.updates
        .lock()
        .unwrap()
        .push(basic_group_update(3, "member"));
    wait_for_telegram_cursor(&state, "main", 3).await;
    let requests = support::eventually(
        || async { tg.membership_requests.lock().unwrap().clone() },
        |requests| !requests.is_empty(),
    )
    .await;
    assert_eq!(
        requests.last(),
        Some(&json!({"chat_id": -500, "user_id": 42}))
    );
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["id"], id);

    // A deleted basic group can retain the bot's old member status.
    // A second bot has a saved seat but is offline during the check.
    sqlx::query("INSERT INTO bots (id, slug) VALUES ('00000000-0000-4000-8000-000000000001', 'offline-peer')")
        .execute(state.pool().as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO channel_seats (channel_id, bot_id, role) VALUES (?1, '00000000-0000-4000-8000-000000000001', 'member')")
        .bind(&id).execute(state.pool().as_ref()).await.unwrap();
    let stale_member = json!({"ok": true, "result": {"status": "member"}});
    tg.deleted_groups.lock().unwrap().insert(-500);
    tg.membership_responses.lock().unwrap().insert(
        -500,
        VecDeque::from([
            (StatusCode::OK, stale_member.clone()),
            (StatusCode::OK, stale_member),
        ]),
    );
    let (status, response) = api
        .call(
            Method::PUT,
            "/api/bots/main/telegram",
            Some(json!({"botToken": VALID_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let (_, channels) = support::eventually(
        || api.call(Method::GET, "/api/channels", None),
        |(_, channels)| channels.as_array().is_some_and(Vec::is_empty),
    )
    .await;
    assert_eq!(channels, json!([]));
    assert_eq!(
        tg.membership_requests.lock().unwrap().len(),
        requests.len() + 2
    );
    let (status, attention) = api.call(Method::GET, "/api/attention", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(attention["summary"]["pendingChannels"], 0, "{attention}");
}

#[tokio::test]
async fn reconciliation_skips_ambiguous_group_and_confirms_departures() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    let mut first =
        group_membership_update(2, json!({"status": "left"}), json!({"status": "member"}));
    first["my_chat_member"]["chat"]["id"] = json!(-400);
    first["my_chat_member"]["chat"]["title"] = json!("Still accessible");
    tg.updates.lock().unwrap().extend([
        first,
        group_membership_update(3, json!({"status": "left"}), json!({"status": "member"})),
    ]);
    wait_for_telegram_cursor(&state, "main", 3).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 2, "{channels}");
    let retained_id = channels
        .as_array()
        .unwrap()
        .iter()
        .find(|channel| channel["externalChatId"] == "-400")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let ambiguous =
        json!({"ok": false, "error_code": 400, "description": "Bad Request: invalid query"});
    let missing =
        json!({"ok": false, "error_code": 400, "description": "Bad Request: chat not found"});
    {
        let mut responses = tg.membership_responses.lock().unwrap();
        responses.insert(-400, VecDeque::from([(StatusCode::BAD_REQUEST, ambiguous)]));
        responses.insert(
            -500,
            VecDeque::from([
                (StatusCode::BAD_REQUEST, missing.clone()),
                (StatusCode::BAD_REQUEST, missing),
            ]),
        );
    }
    let (status, response) = api
        .call(
            Method::PUT,
            "/api/bots/main/telegram",
            Some(json!({"botToken": VALID_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let (_, channels) = support::eventually(
        || api.call(Method::GET, "/api/channels", None),
        |(_, channels)| channels.as_array().is_some_and(|items| items.len() == 1),
    )
    .await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["id"], retained_id);
    assert_eq!(
        channels[0]["seats"][0]["botId"],
        rushdino_common::bot_identity::main_id(state.pool().as_ref())
            .await
            .unwrap()
    );
    assert_eq!(
        tg.membership_requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| r["chat_id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [-400, -500, -500]
    );

    // A negative first check followed by a present confirmation must preserve the seat.
    tg.membership_responses.lock().unwrap().insert(
        -400,
        VecDeque::from([
            (
                StatusCode::OK,
                json!({"ok": true, "result": {"status": "left"}}),
            ),
            (
                StatusCode::OK,
                json!({"ok": true, "result": {"status": "member"}}),
            ),
        ]),
    );
    let (status, response) = api
        .call(
            Method::PUT,
            "/api/bots/main/telegram",
            Some(json!({"botToken": VALID_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let requests = support::eventually(
        || async { tg.membership_requests.lock().unwrap().clone() },
        |requests| requests.len() >= 5,
    )
    .await;
    assert_eq!(requests.len(), 5, "{requests:?}");
    // Cursor progress ensures the poller has passed the confirmation's lock.
    tg.updates.lock().unwrap().push(json!({"update_id": 4}));
    wait_for_telegram_cursor(&state, "main", 4).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["id"], retained_id);
    assert_eq!(
        channels[0]["seats"][0]["botId"],
        rushdino_common::bot_identity::main_id(state.pool().as_ref())
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn two_group_accounts_route_one_reply_and_keep_working_after_the_lead_leaves() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    let (status, body) = api.call(Method::POST, "/api/bots", Some(json!({
        "name": "sales", "description": "Answers customers", "systemPrompt": "You are Sales.",
        "inboxEnabled": true, "create": true, "greet": false
    }))).await;
    assert!(status.is_success(), "{status} {body}");
    for (bot, token) in [("main", VALID_TOKEN), ("sales", SECOND_TOKEN)] {
        let (status, body) = api
            .call(
                Method::PUT,
                &format!("/api/bots/{bot}/telegram"),
                Some(json!({"botToken": token})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    tg.sent_accounts.lock().unwrap().clear();

    tg.updates.lock().unwrap().push(group_membership_update(
        2,
        json!({"status": "left"}),
        json!({"status": "member"}),
    ));
    wait_for_telegram_cursor(&state, "main", 2).await;
    tg.second_updates
        .lock()
        .unwrap()
        .push(group_membership_update(
            2,
            json!({"status": "left"}),
            json!({"status": "member"}),
        ));
    wait_for_telegram_cursor(&state, "sales", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["state"], "active");
    let seats = channels[0]["seats"].as_array().unwrap();
    assert_eq!(seats.len(), 2, "{channels}");
    let main_bot_id = rushdino_common::bot_identity::main_id(state.pool().as_ref())
        .await
        .unwrap();
    let sales_bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
        .await
        .unwrap();
    assert!(seats
        .iter()
        .any(|seat| seat["botId"] == main_bot_id && seat["role"] == "lead"));
    assert!(seats
        .iter()
        .any(|seat| seat["botId"] == sales_bot_id && seat["role"] == "member"));
    let id = channels[0]["id"].as_str().unwrap();
    let customer = json!({"id": 55, "is_bot": false, "username": "anna", "first_name": "Anna"});
    // Both accounts receive each human message, but only the selected account replies.
    for (update, message_id, text, expected_account) in [
        (3, 100, "hello from telegram", VALID_TOKEN),
        (5, 101, "hello from telegram @sales_test_bot", SECOND_TOKEN),
    ] {
        let message = group_update(update, message_id, customer.clone(), text);
        tg.updates.lock().unwrap().push(message.clone());
        tg.second_updates.lock().unwrap().push(message);
        // A later no-op is a processing barrier for both copies of the message.
        let barrier = group_membership_update(
            update + 1,
            json!({"status": "member"}),
            json!({"status": "member"}),
        );
        tg.updates.lock().unwrap().push(barrier.clone());
        tg.second_updates.lock().unwrap().push(barrier);
        wait_for_telegram_cursor(&state, "main", update + 1).await;
        wait_for_telegram_cursor(&state, "sales", update + 1).await;
        let expected_count = if update == 3 { 1 } else { 2 };
        let sent = support::eventually(
            || async { tg.sent_messages.lock().unwrap().clone() },
            |sent| sent.len() >= expected_count,
        )
        .await;
        assert_eq!(sent.len(), expected_count, "{sent:?}");
        assert_eq!(
            sent[expected_count - 1],
            (-500, "Hello back from Dino".to_owned())
        );
        assert_eq!(
            tg.sent_accounts.lock().unwrap()[expected_count - 1],
            format!("bot{expected_account}")
        );
    }

    tg.updates.lock().unwrap().push(group_membership_update(
        7,
        json!({"status": "member"}),
        json!({"status": "left"}),
    ));
    wait_for_telegram_cursor(&state, "main", 7).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels.as_array().unwrap().len(), 1, "{channels}");
    assert_eq!(channels[0]["id"], id);
    let seats = channels[0]["seats"].as_array().unwrap();
    assert_eq!(seats.len(), 1, "{channels}");
    assert_eq!(
        seats[0]["botId"],
        rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
            .await
            .unwrap()
    );
    assert_eq!(seats[0]["role"], "lead");
    tg.second_updates.lock().unwrap().push(group_update(
        7,
        102,
        customer,
        "hello from telegram after departure",
    ));
    wait_for_telegram_cursor(&state, "sales", 7).await;
    let sent = support::eventually(
        || async { tg.sent_messages.lock().unwrap().clone() },
        |sent| sent.len() >= 3,
    )
    .await;
    assert_eq!(sent, vec![(-500, "Hello back from Dino".to_owned()); 3]);
    assert_eq!(
        *tg.sent_accounts.lock().unwrap(),
        [
            format!("bot{VALID_TOKEN}"),
            format!("bot{SECOND_TOKEN}"),
            format!("bot{SECOND_TOKEN}")
        ]
    );
    let (_, messages) = api
        .call(Method::GET, &format!("/api/channels/{id}/messages"), None)
        .await;
    assert_eq!(
        messages
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["direction"] == "in")
            .count(),
        3,
        "{messages}"
    );
}

#[tokio::test]
async fn group_member_reacts_to_current_human_message_without_posting_or_waking_peers() {
    const MESSAGE: &str = "I finished the rollout checklist.";
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    let (status, body) = api.call(Method::POST, "/api/bots", Some(json!({
        "name": "sales", "description": "Answers customers", "systemPrompt": "You are Sales.",
        "inboxEnabled": true, "create": true, "greet": false
    }))).await;
    assert!(status.is_success(), "{body}");
    for (bot, token) in [("main", VALID_TOKEN), ("sales", SECOND_TOKEN)] {
        let (status, body) = api
            .call(
                Method::PUT,
                &format!("/api/bots/{bot}/telegram"),
                Some(json!({"botToken": token})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    tg.sent_deliveries.lock().unwrap().clear();
    let joined = group_membership_update(2, json!({"status": "left"}), json!({"status": "member"}));
    tg.updates.lock().unwrap().push(joined.clone());
    wait_for_telegram_cursor(&state, "main", 2).await;
    tg.second_updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "sales", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels[0]["state"], "active", "{channels}");
    let channel = channels[0]["id"].as_str().unwrap().to_owned();

    *tg.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        if last["role"] == "tool" {
            return None;
        }
        let card = support::text_of(last);
        (card.contains("seat: member") && current_channel_message(last)?.contains(MESSAGE))
            .then(|| json!({"tool": "channel_send", "args": {"react_emoji": "👍"}}))
    }));
    *tg.responder.lock().unwrap() = Some(Arc::new(|body| {
        let messages = body["messages"].as_array()?;
        let current = messages.iter().rev().find(|m| m["role"] == "user")?;
        current_channel_message(current)?
            .contains(MESSAGE)
            .then(|| "[NO_REPLY]".to_owned())
    }));
    let human = json!({"id": 55, "is_bot": false, "first_name": "Anna"});
    let update = group_update(3, 100, human.clone(), MESSAGE);
    tg.updates.lock().unwrap().push(update.clone());
    tg.second_updates.lock().unwrap().push(update);

    let reactions = support::eventually(
        || async { tg.reactions.lock().unwrap().clone() },
        |reactions| !reactions.is_empty(),
    )
    .await;
    assert_eq!(
        reactions,
        vec![(
            format!("bot{SECOND_TOKEN}"),
            json!({
                "chat_id": -500, "message_id": 100,
                "reaction": [{"type": "emoji", "emoji": "👍"}], "is_big": false
            })
        )]
    );
    let turns = support::eventually(|| async {
        sqlx::query_as::<_, (String, String)>("SELECT turn.bot_id, request.state FROM channel_message_turns turn JOIN channel_messages source ON source.id=turn.inbound_id JOIN bot_messages request ON request.id=turn.agent_message_id WHERE source.channel_id=?1 AND source.direction='in' AND source.platform_message_id='100' ORDER BY (SELECT is_main FROM bots WHERE id=turn.bot_id) DESC")
            .bind(&channel).fetch_all(state.pool().as_ref()).await.unwrap()
    }, |turns| turns.len() == 2 && turns.iter().all(|turn| turn.1 == "processed")).await;
    let main_bot_id = rushdino_common::bot_identity::main_id(state.pool().as_ref())
        .await
        .unwrap();
    let sales_bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
        .await
        .unwrap();
    assert_eq!(
        turns,
        vec![
            (main_bot_id, "processed".into()),
            (sales_bot_id, "processed".into())
        ]
    );

    // The same platform message may arrive again under a later update ID.
    let replay = group_update(4, 100, human, MESSAGE);
    tg.updates.lock().unwrap().push(replay.clone());
    tg.second_updates.lock().unwrap().push(replay);
    wait_for_telegram_cursor(&state, "main", 4).await;
    wait_for_telegram_cursor(&state, "sales", 4).await;
    assert_eq!(
        tg.reactions.lock().unwrap().len(),
        1,
        "replay repeated the reaction"
    );
    assert!(
        tg.sent_messages.lock().unwrap().is_empty(),
        "reaction produced a text message"
    );
    let peer_turns: i64 = sqlx::query_scalar("SELECT count(*) FROM channel_message_turns turn JOIN channel_messages source ON source.id=turn.inbound_id WHERE source.channel_id=?1 AND source.direction='out'")
        .bind(&channel).fetch_one(state.pool().as_ref()).await.unwrap();
    assert_eq!(peer_turns, 0, "reaction woke a peer");
}

#[tokio::test]
async fn group_discussion_context_crosses_bot_seats_and_quiet_turns_stay_silent() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    let (status, body) = api.call(Method::POST, "/api/bots", Some(json!({
        "name": "sales", "description": "Answers customers", "systemPrompt": "You are Sales.",
        "inboxEnabled": true, "create": true, "greet": false
    }))).await;
    assert!(status.is_success(), "{status} {body}");
    for (bot, token) in [("main", VALID_TOKEN), ("sales", SECOND_TOKEN)] {
        let (status, body) = api
            .call(
                Method::PUT,
                &format!("/api/bots/{bot}/telegram"),
                Some(json!({"botToken": token})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let joined = group_membership_update(1, json!({"status": "left"}), json!({"status": "member"}));
    tg.updates.lock().unwrap().push(joined.clone());
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.second_updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "sales", 1).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    let channel = channels[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(channels[0]["seats"].as_array().unwrap().len(), 2);
    let (status, body) = api
        .call(
            Method::PATCH,
            &format!("/api/channels/{channel}"),
            Some(json!({"state": "active"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let anna = json!({"id": 55, "is_bot": false, "username": "anna", "first_name": "Anna"});
    let binh = json!({"id": 56, "is_bot": false, "username": "binh", "first_name": "Binh"});
    let clara = json!({"id": 57, "is_bot": false, "username": "clara", "first_name": "Clara"});
    let question =
        "mango peer question: @sales_test_bot a full rollout risks outages; what do you think?";
    let peer = group_update(2, 100, anna, question);
    tg.updates.lock().unwrap().push(peer.clone());
    tg.second_updates.lock().unwrap().push(peer);
    let sent = support::eventually(
        || async { tg.sent_messages.lock().unwrap().clone() },
        |s| !s.is_empty(),
    )
    .await;
    assert_eq!(
        sent,
        [(-500, "A staged rollout limits the risk.".to_owned())]
    );
    assert_eq!(
        tg.sent_accounts.lock().unwrap()[0],
        format!("bot{SECOND_TOKEN}")
    );
    let peer_request = provider_request(&tg, "mango peer question", false).await;
    assert_request_contains(&peer_request, &["Attention: direct mention"], &[]);
    let delivered = support::eventually(|| async {
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM channel_messages WHERE channel_id=?1 AND direction='out' AND text='A staged rollout limits the risk.' AND state='sent')")
            .bind(&channel).fetch_one(state.pool().as_ref()).await.unwrap()
    }, |done| *done).await;
    assert!(delivered, "peer reply was not recorded as sent");

    let quiet = group_update(3, 1002, binh, "mango quiet aside: I need coffee.");
    tg.updates.lock().unwrap().push(quiet.clone());
    tg.second_updates.lock().unwrap().push(quiet);
    let quiet_request = provider_request(&tg, "mango quiet aside", false).await;
    assert_request_contains(&quiet_request, &["Attention: ambient conversation"], &[]);
    let skipped = support::eventually(|| async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM channel_messages WHERE channel_id=?1 AND direction='out' AND text='[NO_REPLY]' AND state='skipped'")
            .bind(&channel).fetch_one(state.pool().as_ref()).await.unwrap()
    }, |count| *count >= 2).await;
    assert_eq!(skipped, 2, "both quiet turns must finish: {quiet_request}");
    assert_eq!(tg.sent_messages.lock().unwrap().len(), 1);

    let useful = group_update(
        4,
        1003,
        clara,
        "mango useful follow-up: would a pilot help?",
    );
    tg.updates.lock().unwrap().push(useful.clone());
    tg.second_updates.lock().unwrap().push(useful);
    let request = support::eventually(
        || async {
            tg.requests
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|request| {
                    request["messages"].as_array().is_some_and(|messages| {
                        messages
                            .iter()
                            .rev()
                            .find(|message| message["role"] == "user")
                            .is_some_and(|message| {
                                let text = support::text_of(message);
                                text.contains("mango useful follow-up")
                                    && text.contains("seat: lead")
                            })
                    })
                })
                .cloned()
        },
        |request| request.is_some(),
    )
    .await
    .expect("lead did not consider follow-up");
    assert_request_contains(&request, &["Attention: ambient conversation"], &[]);
    for (bot, turn) in [("sales", &peer_request), ("main", &request)] {
        assert!(
            turn["messages"].as_array().unwrap().iter().any(|message| {
                matches!(message["role"].as_str(), Some("system" | "developer"))
                    && support::text_of(message).contains("reconsider when evidence changes")
                    && support::text_of(message).contains("return exactly [NO_REPLY]")
            }),
            "group participation instructions missing for {bot}"
        );
        assert!(
            turn["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| { tool["function"]["name"] == "history" || tool["name"] == "history" }),
            "group history tool missing for {bot}"
        );
    }
    let provider_text = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(support::text_of)
        .collect::<Vec<_>>()
        .join("\n");
    for author in ["Anna", "Binh", "Clara"] {
        assert!(
            provider_text.contains(author),
            "missing author {author}: {provider_text}"
        );
    }
    let excerpt_line = provider_text
        .lines()
        .find(|line| line.starts_with("[{\"at\":"))
        .unwrap_or_else(|| panic!("missing public discussion excerpt: {provider_text}"));
    let excerpt: Value = serde_json::from_str(excerpt_line).expect("valid discussion excerpt");
    let entries = excerpt.as_array().unwrap();
    for (speaker, content) in [
        ("Anna", question),
        ("Binh", "mango quiet aside: I need coffee."),
    ] {
        assert!(
            entries
                .iter()
                .any(|entry| entry["speaker"] == speaker && entry["text"] == content),
            "missing attributed message from {speaker}: {excerpt}"
        );
    }
    let sales_bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
        .await
        .unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry["speaker_id"] == sales_bot_id
                && entry["text"] == "A staged rollout limits the risk."),
        "missing peer attribution: {excerpt}"
    );
    let positions: Vec<_> = [
        question,
        "A staged rollout limits the risk.",
        "mango quiet aside: I need coffee.",
    ]
    .iter()
    .map(|text| {
        entries
            .iter()
            .position(|entry| entry["text"] == *text)
            .unwrap_or_else(|| panic!("missing {text:?} in excerpt: {excerpt}"))
    })
    .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "discussion is out of order: {excerpt}"
    );
    let sent = support::eventually(
        || async { tg.sent_messages.lock().unwrap().clone() },
        |s| s.len() >= 2,
    )
    .await;
    assert_eq!(
        sent,
        [
            (-500, "A staged rollout limits the risk.".to_owned()),
            (
                -500,
                "I favor a pilot. What failure rate would make us roll it back?".to_owned()
            )
        ]
    );
    assert_eq!(
        *tg.sent_accounts.lock().unwrap(),
        [format!("bot{SECOND_TOKEN}"), format!("bot{VALID_TOKEN}")]
    );
    wait_for_telegram_cursor(&state, "main", 4).await;
    wait_for_telegram_cursor(&state, "sales", 4).await;
    let excerpt_copies: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages WHERE content LIKE 'Recent public channel discussion%'",
    )
    .fetch_one(state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(
        excerpt_copies, 0,
        "public excerpts were copied into bot transcripts"
    );
}

#[tokio::test]
async fn group_peers_continue_a_human_request_via_delivered_posts() {
    const REQUEST: &str = "2 đứa tự làm quen với nhau đi";
    const INTRO: &str = "Tụi em biết nhau rồi anh. Sales, hôm nay cậu muốn bàn chuyện gì?";
    const REPLY: &str = "Dino, mình muốn bàn cách hỗ trợ khách tốt hơn.";
    const SIGNOFF: &str = "Ừ Sales, mình cùng bàn tiếp nhé.";
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    let (status, body) = api.call(Method::POST, "/api/bots", Some(json!({
        "name": "sales", "description": "Answers customers", "systemPrompt": "You are Sales.",
        "inboxEnabled": true, "create": true, "greet": false
    }))).await;
    assert!(status.is_success(), "{body}");
    for (bot, token) in [("main", VALID_TOKEN), ("sales", SECOND_TOKEN)] {
        let (status, body) = api
            .call(
                Method::PUT,
                &format!("/api/bots/{bot}/telegram"),
                Some(json!({"botToken": token})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    tg.sent_accounts.lock().unwrap().clear();
    tg.sent_deliveries.lock().unwrap().clear();
    let joined = group_membership_update(2, json!({"status": "left"}), json!({"status": "member"}));
    tg.updates.lock().unwrap().push(joined.clone());
    wait_for_telegram_cursor(&state, "main", 2).await;
    tg.second_updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "sales", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels[0]["state"], "active", "{channels}");
    let channel = channels[0]["id"].as_str().unwrap().to_owned();

    let main_bot_id = rushdino_common::bot_identity::main_id(state.pool().as_ref())
        .await
        .unwrap();
    let sales_bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
        .await
        .unwrap();
    let (tool_main, tool_sales) = (main_bot_id.clone(), sales_bot_id.clone());
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        if messages.last()?["role"] == "tool" {
            return None;
        }
        let current = current_channel_message(messages.last()?)?;
        let args = if current.contains(REPLY) {
            return None;
        } else if current.contains(INTRO) {
            json!({"next_bot_id": tool_main, "reply_to_message_id": "1001"})
        } else if current.contains(REQUEST)
            && !support::text_of(messages.last()?).contains("seat: member")
        {
            json!({"next_bot_id": tool_sales})
        } else {
            return None;
        };
        Some(json!({"tool": "channel_send", "args": args}))
    }));
    let (card_main, card_sales) = (main_bot_id.clone(), sales_bot_id.clone());
    *tg.responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        let current = messages.iter().rev().find(|m| m["role"] == "user")?;
        let text = current_channel_message(current)?;
        let card = support::text_of(current);
        let (teammate, username) = if card.contains("seat: member") {
            (card_main.as_str(), "@rushdino_test_bot")
        } else {
            (card_sales.as_str(), "@sales_test_bot")
        };
        let knows_team = messages.iter().any(|message| {
            matches!(message["role"].as_str(), Some("system" | "developer"))
                && support::text_of(message).contains("already know each other as teammates")
        }) && card.lines().any(|line| {
            line.starts_with("- Teammates you already know from the same RushDino team:")
                && line.contains(username)
                && line.contains(&format!("bot id: {teammate}"))
        });
        if text.contains(REPLY) {
            Some(
                if knows_team {
                    SIGNOFF
                } else {
                    "Missing teammate context"
                }
                .to_owned(),
            )
        } else if text.contains(INTRO) {
            Some(
                if knows_team {
                    REPLY
                } else {
                    "Missing teammate context"
                }
                .to_owned(),
            )
        } else if text.contains(REQUEST) {
            Some(
                if card.contains("seat: member") {
                    "[NO_REPLY]"
                } else if !knows_team {
                    "Missing teammate context"
                } else {
                    INTRO
                }
                .to_owned(),
            )
        } else {
            None
        }
    }));
    let human = group_update(
        3,
        100,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        REQUEST,
    );
    tg.updates.lock().unwrap().push(human.clone());
    tg.second_updates.lock().unwrap().push(human);

    let sent = support::eventually(
        || async { tg.sent_deliveries.lock().unwrap().clone() },
        |s| s.len() >= 3,
    )
    .await;
    assert_eq!(sent.len(), 3, "{sent:?}");
    for (index, (token, text)) in [
        (VALID_TOKEN, INTRO),
        (SECOND_TOKEN, REPLY),
        (VALID_TOKEN, SIGNOFF),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(sent[index].0, format!("bot{token}"));
        assert_eq!(sent[index].1["chat_id"], -500);
        assert_eq!(sent[index].1["text"], *text);
    }
    assert!(sent[0].1.get("reply_parameters").is_none());
    assert_eq!(sent[1].1["reply_parameters"]["message_id"], 1001);
    assert!(sent[2].1.get("reply_parameters").is_none());
    let rows = support::eventually(|| async {
        sqlx::query_as::<_, (String, String, String, Option<String>)>("SELECT bot_id, text, state, platform_message_id FROM channel_messages WHERE channel_id=?1 AND direction='out' AND state='sent' ORDER BY rowid")
            .bind(&channel).fetch_all(state.pool().as_ref()).await.unwrap()
    }, |rows| rows.len() == 3 && rows.iter().all(|row| row.2 == "sent")).await;
    assert_eq!(
        rows,
        vec![
            (
                main_bot_id.clone(),
                INTRO.into(),
                "sent".into(),
                Some("1001".into())
            ),
            (
                sales_bot_id.clone(),
                REPLY.into(),
                "sent".into(),
                Some("1011".into())
            ),
            (
                main_bot_id.clone(),
                SIGNOFF.into(),
                "sent".into(),
                Some("1021".into())
            )
        ]
    );
    let human_turns = support::eventually(|| async {
        sqlx::query_as::<_, (String, String)>("SELECT turn.bot_id, request.state FROM channel_message_turns turn JOIN channel_messages source ON source.id=turn.inbound_id JOIN bot_messages request ON request.id=turn.agent_message_id WHERE source.channel_id=?1 AND source.direction='in' AND source.platform_message_id='100' ORDER BY (SELECT is_main FROM bots WHERE id=turn.bot_id) DESC")
            .bind(&channel).fetch_all(state.pool().as_ref()).await.unwrap()
    }, |rows| rows.len() == 2 && rows.iter().all(|row| row.1 == "processed")).await;
    assert_eq!(
        human_turns,
        vec![
            (main_bot_id.clone(), "processed".into()),
            (sales_bot_id.clone(), "processed".into())
        ]
    );
    let human_messages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM channel_messages WHERE channel_id=?1 AND direction='in'",
    )
    .bind(&channel)
    .fetch_one(state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(human_messages, 1);
    let skipped = support::eventually(|| async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM channel_messages WHERE channel_id=?1 AND direction='out' AND bot_id=(SELECT id FROM bots WHERE slug='sales') AND state='skipped' AND text='[NO_REPLY]'")
            .bind(&channel).fetch_one(state.pool().as_ref()).await.unwrap()
    }, |count| *count == 1).await;
    assert_eq!(skipped, 1);
    let turns = support::eventually(
        || async {
            sqlx::query_as::<_, (String, String, String, String)>(
                "SELECT source.bot_id, source.platform_message_id, turn.bot_id, request.state \
                 FROM channel_message_turns turn JOIN channel_messages source ON source.id=turn.inbound_id \
                 JOIN bot_messages request ON request.id=turn.agent_message_id \
                 WHERE source.channel_id=?1 AND source.direction='out' ORDER BY source.rowid",
            )
            .bind(&channel)
            .fetch_all(state.pool().as_ref())
            .await
            .unwrap()
        },
        |rows| rows.len() == 2 && rows.iter().all(|row| row.3 == "processed"),
    )
    .await;
    assert_eq!(
        turns,
        vec![
            (
                main_bot_id.clone(),
                "1001".into(),
                sales_bot_id.clone(),
                "processed".into()
            ),
            (
                sales_bot_id.clone(),
                "1011".into(),
                main_bot_id.clone(),
                "processed".into()
            )
        ]
    );
    let requests = tg.requests.lock().unwrap().clone();
    for (message, seat, username, teammate) in [
        (REQUEST, "lead", "@sales_test_bot", sales_bot_id.as_str()),
        (
            REQUEST,
            "member",
            "@rushdino_test_bot",
            main_bot_id.as_str(),
        ),
        (INTRO, "member", "@rushdino_test_bot", main_bot_id.as_str()),
        (REPLY, "lead", "@sales_test_bot", sales_bot_id.as_str()),
    ] {
        assert!(
            requests.iter().any(|request| {
                let Some(messages) = request["messages"].as_array() else {
                    return false;
                };
                let guidance = messages.iter().any(|entry| {
                    matches!(entry["role"].as_str(), Some("system" | "developer"))
                        && support::text_of(entry).contains("already know each other as teammates")
                });
                guidance
                    && messages.iter().any(|entry| {
                        let card = support::text_of(entry);
                        current_channel_message(entry).is_some_and(|current| current == message)
                            && card.contains(&format!("seat: {seat}"))
                            && card.lines().any(|line| {
                                line.starts_with(
                                    "- Teammates you already know from the same RushDino team:",
                                ) && line.contains(username)
                                    && line.contains(&format!("bot id: {teammate}"))
                            })
                    })
            }),
            "missing trusted teammate context for {seat}: {message}"
        );
    }
    for (message, username, id) in [
        (INTRO, "@rushdino_test_bot", "1001"),
        (REPLY, "@sales_test_bot", "1011"),
    ] {
        assert!(
            requests.iter().any(|request| {
                request["messages"].as_array().is_some_and(|messages| {
                    messages.iter().any(|entry| {
                        let text = support::text_of(entry);
                        text.contains(message)
                            && text.contains(&format!("Current message id: {id}"))
                            && text.lines().any(|line| {
                                line.contains("Sender:")
                                    && line.contains(username)
                                    && line.contains("role: bot")
                            })
                    })
                })
            }),
            "missing peer identity for {message}: {requests:?}"
        );
    }
    let echo = group_update(
        4,
        1001,
        json!({"id": 42, "is_bot": true, "first_name": "Dino Bot", "username": "rushdino_test_bot"}),
        INTRO,
    );
    tg.updates.lock().unwrap().push(echo.clone());
    tg.second_updates.lock().unwrap().push(echo);
    wait_for_telegram_cursor(&state, "main", 4).await;
    wait_for_telegram_cursor(&state, "sales", 4).await;
    assert_eq!(tg.sent_deliveries.lock().unwrap().len(), 3);
    let inbound_echoes: i64 = sqlx::query_scalar("SELECT count(*) FROM channel_messages WHERE channel_id=?1 AND direction='in' AND platform_message_id='1001'")
        .bind(&channel).fetch_one(state.pool().as_ref()).await.unwrap();
    assert_eq!(inbound_echoes, 0);
}

#[tokio::test]
async fn operator_group_greeting_reaches_each_speaking_seat_once() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    let (status, body) = api.call(Method::POST, "/api/bots", Some(json!({
        "name": "sales", "description": "Answers customers", "systemPrompt": "You are Sales.",
        "inboxEnabled": true, "create": true, "greet": false
    }))).await;
    assert!(status.is_success(), "{body}");
    for (bot, token) in [("main", VALID_TOKEN), ("sales", SECOND_TOKEN)] {
        let (status, body) = api
            .call(
                Method::PUT,
                &format!("/api/bots/{bot}/telegram"),
                Some(json!({"botToken": token})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    tg.sent_accounts.lock().unwrap().clear();
    tg.sent_deliveries.lock().unwrap().clear();
    let joined = group_membership_update(2, json!({"status": "left"}), json!({"status": "member"}));
    tg.updates.lock().unwrap().push(joined.clone());
    wait_for_telegram_cursor(&state, "main", 2).await;
    tg.second_updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "sales", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert_eq!(channels[0]["state"], "active", "{channels}");
    let channel = channels[0]["id"].as_str().unwrap();
    let greeting = group_update(
        3,
        100,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        "ê hello mọi người",
    );
    tg.updates.lock().unwrap().push(greeting.clone());
    wait_for_telegram_cursor(&state, "main", 3).await;
    tg.second_updates.lock().unwrap().push(greeting);
    let sent = support::eventually(
        || async { tg.sent_messages.lock().unwrap().clone() },
        |s| s.len() >= 2,
    )
    .await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    let deliveries = tg.sent_deliveries.lock().unwrap().clone();
    for (account, answer) in [
        (VALID_TOKEN, "Chào mọi người!"),
        (SECOND_TOKEN, "Chào Dino! Sales cũng có mặt đây."),
    ] {
        let body = &deliveries
            .iter()
            .find(|(a, _)| a == &format!("bot{account}"))
            .expect("account did not post")
            .1;
        assert_eq!(body["text"], answer);
        assert_eq!(body["chat_id"], -500);
        assert!(body.get("reply_parameters").is_none(), "{body}");
    }
    let requests = tg.requests.lock().unwrap().clone();
    let turns: Vec<_> = requests
        .iter()
        .filter(|r| {
            r["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .rev()
                    .find(|m| m["role"] == "user")
                    .is_some_and(|m| support::text_of(m).contains("ê hello mọi người"))
            })
        })
        .collect();
    assert_eq!(turns.len(), 2, "expected one provider turn per seat");
    let main_services = api.get("/api/bots/main/service-identities").await;
    let peer_services = api.get("/api/bots/sales/service-identities").await;
    let main_id = experience::service_id(&main_services, "telegram");
    let peer_id = experience::service_id(&peer_services, "telegram");
    assert_ne!(main_id, peer_id);
    let main_bot_id = rushdino_common::bot_identity::main_id(state.pool().as_ref())
        .await
        .unwrap();
    let sales_bot_id = rushdino_common::bot_identity::resolve(state.pool().as_ref(), "sales")
        .await
        .unwrap();
    for (bot, service_id) in [
        (main_bot_id.as_str(), main_id),
        (sales_bot_id.as_str(), peer_id),
    ] {
        let traces = api
            .get(&format!("/api/traces?serviceIdentityId={service_id}"))
            .await;
        let items = traces["items"].as_array().unwrap();
        assert!(!items.is_empty(), "{traces}");
        assert!(items.iter().all(|item| item["agentId"] == bot), "{traces}");
    }
    for turn in &turns {
        let shared = rushdino_agent::system_prompt::SYSTEM_PROMPT.trim();
        let system = turn["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| matches!(message["role"].as_str(), Some("system" | "developer")))
            .map(support::text_of)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(system.matches(shared).count(), 1);
        assert_eq!(system.matches("return exactly [NO_REPLY]").count(), 1);
        assert!(!system.contains("After a confirmed save"));
        assert!(!system.contains("In this Telegram DM"));
        assert!(system.contains("group's language and tone"));
        assert!(system.contains("Members may join in their own voice or listen"));
    }
    for (seat, account) in [
        ("lead", "@rushdino_test_bot"),
        ("member", "@sales_test_bot"),
    ] {
        assert!(
            turns.iter().any(|r| {
                let text = r["messages"].to_string();
                text.contains(&format!("seat: {seat}"))
                    && text.contains(account)
                    && text.contains("Attention: ambient conversation")
            }),
            "missing {seat} card: {turns:?}"
        );
    }
    // Re-deliver the same platform message under later update IDs on both accounts.
    let duplicate = group_update(
        4,
        100,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        "ê hello mọi người",
    );
    tg.updates.lock().unwrap().push(duplicate.clone());
    tg.second_updates.lock().unwrap().push(duplicate);
    wait_for_telegram_cursor(&state, "main", 4).await;
    wait_for_telegram_cursor(&state, "sales", 4).await;
    let counts: (i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM channel_messages WHERE channel_id=?1 AND direction='in' AND platform_message_id='100'), (SELECT count(*) FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id WHERE m.channel_id=?1 AND m.platform_message_id='100')")
        .bind(channel).fetch_one(state.pool().as_ref()).await.unwrap();
    assert_eq!(counts, (1, 2));
    assert_eq!(tg.sent_messages.lock().unwrap().len(), 2);

    // Telegram privacy settings may deliver an ambient message to only one account.
    tg.second_updates.lock().unwrap().push(group_update(
        5,
        101,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        "hello from telegram, private delivery",
    ));
    let skipped = support::eventually(|| async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM channel_messages WHERE channel_id=?1 AND direction='out' AND text='[NO_REPLY]' AND state='skipped'")
            .bind(channel).fetch_one(state.pool().as_ref()).await.unwrap()
    }, |count| *count >= 1).await;
    assert_eq!(skipped, 1);
    let turns: i64 = sqlx::query_scalar("SELECT count(*) FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id WHERE m.channel_id=?1 AND m.platform_message_id='101'")
        .bind(channel).fetch_one(state.pool().as_ref()).await.unwrap();
    assert_eq!(
        turns, 1,
        "only the account receiving the update may consider it"
    );
    assert_eq!(tg.sent_messages.lock().unwrap().len(), 2);

    // Bot-authored Telegram echoes are not human messages and cannot start another round.
    let echo = group_update(
        6,
        102,
        json!({"id": 43, "is_bot": true, "username": "sales_test_bot", "first_name": "Sales Bot"}),
        "echo from a bot",
    );
    tg.updates.lock().unwrap().push(echo.clone());
    tg.second_updates.lock().unwrap().push(echo);
    wait_for_telegram_cursor(&state, "main", 6).await;
    wait_for_telegram_cursor(&state, "sales", 6).await;
    let echoes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM channel_messages WHERE channel_id=?1 AND platform_message_id='102'",
    )
    .bind(channel)
    .fetch_one(state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(echoes, 0);
    assert_eq!(tg.sent_messages.lock().unwrap().len(), 2);

    // A human replying directly to Sales keeps the conversation with Sales.
    let mut direct = group_update(
        7,
        104,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        "hello from telegram, one for Sales",
    );
    direct["message"]["reply_to_message"] = json!({
        "message_id": 1011, "chat": direct["message"]["chat"],
        "from": {"id": 43, "is_bot": true, "username": "sales_test_bot"}
    });
    tg.updates.lock().unwrap().push(direct.clone());
    tg.second_updates.lock().unwrap().push(direct);
    wait_for_telegram_cursor(&state, "main", 7).await;
    wait_for_telegram_cursor(&state, "sales", 7).await;
    let targeted = support::eventually(
        || async { tg.sent_deliveries.lock().unwrap().clone() },
        |s| s.len() >= 3,
    )
    .await;
    assert_eq!(targeted.len(), 3);
    assert_eq!(targeted[2].0, format!("bot{SECOND_TOKEN}"));
    assert!(targeted[2].1.get("reply_parameters").is_none());

    // An observer receiving a message alone cannot initiate a turn or post.
    sqlx::query("UPDATE channel_seats SET role='observer' WHERE channel_id=?1 AND bot_id=(SELECT id FROM bots WHERE slug='sales')")
        .bind(channel)
        .execute(state.pool().as_ref())
        .await
        .unwrap();
    tg.second_updates.lock().unwrap().push(group_update(
        8,
        105,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        "hello from telegram, observer only",
    ));
    wait_for_telegram_cursor(&state, "sales", 8).await;
    let observer_turns: i64 = sqlx::query_scalar("SELECT count(*) FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id WHERE m.channel_id=?1 AND m.platform_message_id='105'")
        .bind(channel).fetch_one(state.pool().as_ref()).await.unwrap();
    assert_eq!(observer_turns, 0);
    assert_eq!(tg.sent_messages.lock().unwrap().len(), 3);

    // A plain post in a forum topic still belongs to that topic.
    let mut topic = group_update(
        9,
        106,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        "hello from telegram, in the topic",
    );
    topic["message"]["chat"]["type"] = json!("supergroup");
    topic["message"]["is_topic_message"] = json!(true);
    topic["message"]["message_thread_id"] = json!(37);
    tg.updates.lock().unwrap().push(topic);
    let deliveries = support::eventually(
        || async { tg.sent_deliveries.lock().unwrap().clone() },
        |sent| sent.len() >= 4,
    )
    .await;
    assert_eq!(deliveries.len(), 4);
    assert_eq!(deliveries[3].0, format!("bot{VALID_TOKEN}"));
    let body = &deliveries[3].1;
    assert_eq!(body["chat_id"], -500);
    assert_eq!(body["message_thread_id"], 37);
    assert!(body.get("reply_parameters").is_none(), "{body}");
}

#[tokio::test]
async fn channel_send_photo_from_topic_and_paired_dm_uses_current_destination() {
    const TOPIC: &str = "send the topic photo";
    const DM: &str = "send the private photo";
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    tg.sent_deliveries.lock().unwrap().clear();
    tg.updates.lock().unwrap().push(group_membership_update(
        2,
        json!({"status": "left"}),
        json!({"status": "member"}),
    ));
    wait_for_telegram_cursor(&state, "main", 2).await;

    *tg.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let messages = body["messages"].as_array()?;
        let last = messages.last()?;
        if last["role"] == "tool" {
            return None;
        }
        let input = support::text_of(last);
        let file_id = if input.contains(TOPIC) {
            "topic-photo-id"
        } else if input.contains(DM) {
            "dm-photo-id"
        } else {
            return None;
        };
        Some(json!({"tool": "channel_send", "args": {
            "media": {"kind": "photo", "file_id": file_id}, "text": "caption"
        }}))
    }));
    *tg.responder.lock().unwrap() = Some(Arc::new(|_| Some("[NO_REPLY]".to_owned())));

    let mut topic = group_update(
        3,
        100,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        TOPIC,
    );
    topic["message"]["chat"]["type"] = json!("supergroup");
    topic["message"]["is_topic_message"] = json!(true);
    topic["message"]["message_thread_id"] = json!(37);
    let topic_barrier = tg.llm.pause_request_containing(TOPIC);
    tg.updates.lock().unwrap().push(topic);
    topic_barrier.wait_for_request().await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let actions = tg.chat_actions.lock().unwrap().clone();
    assert!(
        actions.is_empty(),
        "unexpected typing before visible reply text: {actions:?}"
    );
    topic_barrier.release();
    let topic_done = support::eventually(|| async {
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id JOIN bot_messages a ON a.id=t.agent_message_id WHERE m.platform_message_id='100' AND a.state='processed')")
            .fetch_one(state.pool().as_ref()).await.unwrap()
    }, |done| *done).await;
    assert!(topic_done);
    let photos = support::eventually(
        || async { tg.sent_photos.lock().unwrap().clone() },
        |p| !p.is_empty(),
    )
    .await;
    assert_eq!(
        photos,
        vec![(
            format!("bot{VALID_TOKEN}"),
            json!({
                "chat_id": -500, "message_thread_id": 37, "photo": "topic-photo-id", "caption": "caption"
            })
        )]
    );

    let dm_barrier = tg.llm.pause_request_containing(DM);
    push_dm(&tg, 4, 777, DM);
    dm_barrier.wait_for_request().await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let actions = tg.chat_actions.lock().unwrap().clone();
    assert!(
        actions.is_empty(),
        "unexpected typing before visible reply text: {actions:?}"
    );
    dm_barrier.release();
    let photos = support::eventually(
        || async { tg.sent_photos.lock().unwrap().clone() },
        |p| p.len() >= 2,
    )
    .await;
    provider_request(&tg, DM, true).await;
    let dm_completed = support::eventually(
        || async {
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE conversation_id='telegram-dm:' || (SELECT id FROM bots WHERE is_main=1) || ':987654:777' AND state='completed')")
                .fetch_one(state.pool().as_ref()).await.unwrap()
        },
        |done| *done,
    ).await;
    assert!(dm_completed, "the paired DM run did not complete");
    assert_eq!(
        photos,
        vec![
            (
                format!("bot{VALID_TOKEN}"),
                json!({"chat_id": -500, "message_thread_id": 37, "photo": "topic-photo-id", "caption": "caption"})
            ),
            (
                format!("bot{VALID_TOKEN}"),
                json!({"chat_id": 777, "photo": "dm-photo-id", "caption": "caption"})
            ),
        ]
    );
    let text_messages = tg.sent_messages.lock().unwrap().clone();
    assert!(
        text_messages.is_empty(),
        "unexpected text: {text_messages:?}"
    );
}

#[tokio::test]
async fn regular_group_sends_photo_and_video_with_or_without_caption() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    tg.sent_deliveries.lock().unwrap().clear();
    let mut joined =
        group_membership_update(2, json!({"status": "left"}), json!({"status": "member"}));
    joined["my_chat_member"]["chat"]["type"] = json!("group");
    tg.updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "main", 2).await;

    *tg.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        if last["role"] == "tool" {
            return None;
        }
        let message = current_channel_message(last)?;
        let args = match message.as_str() {
            "photo with caption" => {
                json!({"media": {"kind": "photo", "file_id": "photo-captioned"}, "caption": "Photo caption"})
            }
            "photo alone" => json!({"media": {"kind": "photo", "file_id": "photo-alone"}}),
            "video with caption" => {
                json!({"media": {"kind": "video", "file_id": "video-captioned"}, "text": "Video caption"})
            }
            "video alone" => json!({"media": {"kind": "video", "file_id": "video-alone"}}),
            _ => return None,
        };
        Some(json!({"tool": "channel_send", "args": args}))
    }));
    *tg.responder.lock().unwrap() = Some(Arc::new(|_| Some("[NO_REPLY]".to_owned())));

    for (i, prompt) in [
        "photo with caption",
        "photo alone",
        "video with caption",
        "video alone",
    ]
    .iter()
    .enumerate()
    {
        let message_id = 100 + i as i64;
        tg.updates.lock().unwrap().push(group_update(
            3 + i as i64,
            message_id,
            json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
            prompt,
        ));
        let processed = support::eventually(|| async {
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id JOIN bot_messages a ON a.id=t.agent_message_id WHERE m.platform_message_id=?1 AND a.state='processed')")
                .bind(message_id.to_string()).fetch_one(state.pool().as_ref()).await.unwrap()
        }, |done| *done).await;
        assert!(processed, "group turn for {prompt} did not complete");
    }

    let photos = support::eventually(
        || async { tg.sent_photos.lock().unwrap().clone() },
        |sent| sent.len() == 2,
    )
    .await;
    assert_eq!(
        photos,
        vec![
            (
                format!("bot{VALID_TOKEN}"),
                json!({"chat_id": -500, "photo": "photo-captioned", "caption": "Photo caption"})
            ),
            (
                format!("bot{VALID_TOKEN}"),
                json!({"chat_id": -500, "photo": "photo-alone"})
            ),
        ]
    );
    let videos = support::eventually(
        || async { tg.sent_videos.lock().unwrap().clone() },
        |sent| sent.len() == 2,
    )
    .await;
    assert_eq!(videos.len(), 2);
    let videos: Vec<_> = videos
        .into_iter()
        .map(|(account, body)| (account, serde_json::from_slice::<Value>(&body).unwrap()))
        .collect();
    assert_eq!(
        videos,
        vec![
            (
                format!("bot{VALID_TOKEN}"),
                json!({"chat_id": -500, "video": "video-captioned", "caption": "Video caption"})
            ),
            (
                format!("bot{VALID_TOKEN}"),
                json!({"chat_id": -500, "video": "video-alone"})
            ),
        ]
    );
    assert!(
        tg.sent_messages.lock().unwrap().is_empty(),
        "unexpected text message"
    );

    // A group can send existing workspace media with its normal tools.
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    assert!(channels[0].get("tools").is_none(), "{channels}");
    const CLIP: &[u8] = include_bytes!("../fixtures/telegram-video.mp4");
    let work = home
        .path()
        .join("agents")
        .join(
            rushdino_common::bot_identity::main_id(state.pool().as_ref())
                .await
                .unwrap(),
        )
        .join("workspace");
    let photo = work.join("group-photo.png");
    image::RgbImage::new(2, 2).save(&photo).unwrap();
    let image = std::fs::read(photo).unwrap();
    std::fs::write(work.join("restricted-video.mp4"), CLIP).unwrap();
    let outside = home.path().join("outside-photo.png");
    std::fs::write(&outside, &image).unwrap();
    let outside_path = outside.to_string_lossy().into_owned();
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let last = body["messages"].as_array()?.last()?;
        if last["role"] == "tool" {
            return None;
        }
        let message = current_channel_message(last)?;
        let (kind, path) = match message.as_str() {
            "send workspace photo" => ("photo", "group-photo.png"),
            "send workspace video" => ("video", "restricted-video.mp4"),
            "send outside photo" => ("photo", outside_path.as_str()),
            _ => return None,
        };
        Some(json!({"tool": "channel_send", "args": {"media": {"kind": kind, "path": path}}}))
    }));
    for (update, message_id, prompt) in [
        (7, 104, "send workspace photo"),
        (8, 105, "send workspace video"),
        (9, 106, "send outside photo"),
    ] {
        tg.updates.lock().unwrap().push(group_update(
            update,
            message_id,
            json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
            prompt,
        ));
        let result = provider_request(&tg, prompt, true).await;
        let tools = result["tools"].as_array().unwrap();
        let names: Vec<_> = tools
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .collect();
        assert!(names.contains(&"channel_send"), "{names:?}");
        for expected in ["bash", "read"] {
            assert!(
                names.contains(&expected),
                "group missing {expected}: {names:?}"
            );
        }
        assert!(!names.contains(&"space"));
        let last = result["messages"].as_array().unwrap().last().unwrap();
        let outcome = support::text_of(last);
        if prompt == "send outside photo" {
            assert!(
                outcome.starts_with("[tool_error:channel_send]"),
                "{outcome}"
            );
        } else {
            assert!(!outcome.contains("[tool_error:"), "{outcome}");
        }
        let processed = support::eventually(|| async {
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id JOIN bot_messages a ON a.id=t.agent_message_id WHERE m.platform_message_id=?1 AND a.state='processed')")
                .bind(message_id.to_string()).fetch_one(state.pool().as_ref()).await.unwrap()
        }, |done| *done).await;
        assert!(processed, "group turn for {prompt} did not complete");
        if prompt == "send workspace photo" {
            let uploads = support::eventually(
                || async { tg.uploaded_photos.lock().unwrap().clone() },
                |sent| !sent.is_empty(),
            )
            .await;
            assert_eq!(uploads.len(), 1);
            let (account, body) = &uploads[0];
            assert_eq!(account, &format!("bot{VALID_TOKEN}"));
            let contains =
                |needle: &[u8]| body.windows(needle.len()).any(|window| window == needle);
            assert!(contains(b"name=\"chat_id\"\r\n\r\n-500\r\n"));
            assert!(contains(b"name=\"photo\"; filename=\"group-photo.png\""));
            assert!(
                contains(&image),
                "multipart image bytes differ from fixture"
            );
            assert!(
                !contains(b"name=\"message_thread_id\"") && !contains(b"name=\"reply_parameters\"")
            );
        } else if prompt == "send workspace video" {
            let uploads = support::eventually(
                || async { tg.sent_videos.lock().unwrap().clone() },
                |sent| sent.len() >= 3,
            )
            .await;
            assert_eq!(uploads.len(), 3);
            let (account, body) = &uploads[2];
            assert_eq!(account, &format!("bot{VALID_TOKEN}"));
            let contains =
                |needle: &[u8]| body.windows(needle.len()).any(|window| window == needle);
            assert!(contains(b"name=\"chat_id\"\r\n\r\n-500\r\n"));
            assert!(contains(
                b"name=\"video\"; filename=\"restricted-video.mp4\""
            ));
            assert!(contains(CLIP), "multipart video bytes differ from fixture");
            assert!(
                !contains(b"name=\"message_thread_id\"") && !contains(b"name=\"reply_parameters\"")
            );
        }
    }
    assert_eq!(
        tg.uploaded_photos.lock().unwrap().len(),
        1,
        "rejected outside photo was posted"
    );
    assert_eq!(
        tg.sent_photos.lock().unwrap().len(),
        2,
        "unexpected photo post"
    );
    assert_eq!(
        tg.sent_videos.lock().unwrap().len(),
        3,
        "unexpected video post"
    );
    assert!(
        tg.sent_messages.lock().unwrap().is_empty(),
        "unexpected text post"
    );

    // Hold the fixture response while the real shell is downloading to check typing.
    const PROMPT: &str = "download the group video";
    const VIDEO: &[u8] = include_bytes!("../fixtures/telegram-video.mp4");
    let requested = Arc::new(tokio::sync::Semaphore::new(0));
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    let fixture = support::signed::OwnedServer::start(Router::new().route(
        "/group-video.mp4",
        get({
            let requested = requested.clone();
            let release = release.clone();
            move || {
                let requested = requested.clone();
                let release = release.clone();
                async move {
                    requested.add_permits(1);
                    release.acquire().await.unwrap().forget();
                    VIDEO
                }
            }
        }),
    ))
    .await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    let channel_id = channels[0]["id"].as_str().unwrap();
    let thread: String = sqlx::query_scalar("SELECT external_thread_id FROM channels WHERE id=?1")
        .bind(channel_id)
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    assert!(thread.is_empty(), "expected an untopiced group");
    tg.chat_actions.lock().unwrap().clear();
    let command = format!(
        "curl -fsS {}/group-video.mp4 -o group-video.mp4",
        fixture.base
    );
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        let current = messages.iter().rposition(|message| {
            message["role"] == "user"
                && current_channel_message(message).is_some_and(|text| text == PROMPT)
        })?;
        match messages[current + 1..]
            .iter()
            .filter(|message| message["role"] == "tool")
            .count()
        {
            0 => Some(json!({"tool": "bash", "args": {"command": command}})),
            1 => Some(
                json!({"tool": "channel_send", "args": {"media": {"kind": "video", "path": "group-video.mp4"}}}),
            ),
            _ => None,
        }
    }));
    tg.updates.lock().unwrap().push(group_update(
        10,
        107,
        json!({"id": 777, "is_bot": false, "first_name": "Operator"}),
        PROMPT,
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), requested.acquire())
        .await
        .expect("group shell did not request the fixture")
        .unwrap()
        .forget();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let actions = tg.chat_actions.lock().unwrap().clone();
    assert!(
        actions.is_empty(),
        "unexpected typing during tool download: {actions:?}"
    );
    assert_eq!(
        tg.sent_videos.lock().unwrap().len(),
        3,
        "video sent before download completed"
    );
    release.add_permits(1);
    let videos = support::eventually(
        || async { tg.sent_videos.lock().unwrap().clone() },
        |videos| videos.len() == 4,
    )
    .await;
    assert_eq!(videos.len(), 4, "group video not uploaded");
    let (account, body) = &videos[3];
    assert_eq!(account, &format!("bot{VALID_TOKEN}"));
    let contains = |needle: &[u8]| body.windows(needle.len()).any(|window| window == needle);
    assert!(contains(b"name=\"chat_id\"\r\n\r\n-500\r\n"));
    assert!(contains(b"name=\"video\"; filename=\"group-video.mp4\""));
    assert!(contains(VIDEO), "multipart video bytes differ from fixture");
    assert!(!contains(b"name=\"message_thread_id\""));
    assert!(!contains(b"name=\"reply_parameters\""));
    assert_eq!(std::fs::read(work.join("group-video.mp4")).unwrap(), VIDEO);
    let completed = support::eventually(|| async {
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id JOIN bot_messages a ON a.id=t.agent_message_id WHERE m.platform_message_id='107' AND a.state='processed')")
            .fetch_one(state.pool().as_ref()).await.unwrap()
    }, |done| *done).await;
    assert!(completed, "group video turn did not complete");
    assert!(
        tg.sent_messages.lock().unwrap().is_empty(),
        "unexpected text message"
    );
}

#[tokio::test]
async fn group_output_filter_blocks_a_sensitive_reply_before_transport_or_peer_handoff() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    let mut joined =
        group_membership_update(2, json!({"status":"left"}), json!({"status":"member"}));
    joined["my_chat_member"]["chat"]["type"] = json!("group");
    tg.updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "main", 2).await;
    let (_, channels) = api.call(Method::GET, "/api/channels", None).await;
    let channel_id = channels[0]["id"].as_str().unwrap();

    let (status, created) = api.call(Method::POST, "/api/bots", Some(json!({
        "name": "sales", "description": "Answers customers", "systemPrompt": "You are Sales.",
        "inboxEnabled": true, "create": true, "greet": false
    }))).await;
    assert!(status.is_success(), "{created}");
    let (status, connected) = api
        .call(
            Method::PUT,
            "/api/bots/sales/telegram",
            Some(json!({"botToken": SECOND_TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    let mut joined =
        group_membership_update(1, json!({"status": "left"}), json!({"status": "member"}));
    joined["my_chat_member"]["chat"]["type"] = json!("group");
    tg.second_updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "sales", 1).await;
    const FAKE_SECRET: &str = "ghp_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcd";
    let seats: i64 = sqlx::query_scalar("SELECT count(*) FROM channel_seats WHERE channel_id=?1 AND bot_id IN (SELECT id FROM bots WHERE slug IN ('main','sales')) AND role IN ('lead','member')")
        .bind(channel_id).fetch_one(state.pool().as_ref()).await.unwrap();
    assert_eq!(seats, 2, "peer must be present for the output filter check");
    *tg.tool_responder.lock().unwrap() = None;
    *tg.responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        let input = support::text_of(last);
        let message = current_channel_message(last)?;
        if message == "output filter probe" && input.contains("seat: lead") {
            Some(format!("Sales, can you check this {FAKE_SECRET}?"))
        } else if message == "ordinary follow-up" && input.contains("seat: lead") {
            Some("A safe response.".to_owned())
        } else {
            Some("[NO_REPLY]".to_owned())
        }
    }));
    let probe = group_update(
        11,
        108,
        json!({"id": 777, "is_bot": false}),
        "output filter probe",
    );
    tg.updates.lock().unwrap().push(probe.clone());
    tg.second_updates.lock().unwrap().push(probe);
    let blocked_text = format!("Sales, can you check this {FAKE_SECRET}?");
    let blocked = support::eventually(|| async {
        sqlx::query_scalar::<_, String>("SELECT id FROM channel_messages WHERE channel_id=?1 AND direction='out' AND state='failed' AND text=?2 LIMIT 1")
            .bind(channel_id).bind(&blocked_text).fetch_optional(state.pool().as_ref()).await.unwrap()
    }, |id| id.is_some()).await.expect("unsafe final reply was not permanently blocked");
    let peer_turns: i64 =
        sqlx::query_scalar("SELECT count(*) FROM channel_message_turns WHERE inbound_id=?1")
            .bind(&blocked)
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(peer_turns, 0, "blocked output was delivered to a peer");
    assert!(
        tg.sent_messages
            .lock()
            .unwrap()
            .iter()
            .all(|(_, text)| !text.contains(FAKE_SECRET)),
        "blocked output reached Telegram"
    );
    let follow_up = group_update(
        12,
        109,
        json!({"id": 777, "is_bot": false}),
        "ordinary follow-up",
    );
    tg.updates.lock().unwrap().push(follow_up.clone());
    tg.second_updates.lock().unwrap().push(follow_up);
    let messages = support::eventually(
        || async { tg.sent_messages.lock().unwrap().clone() },
        |sent| sent.iter().any(|(_, text)| text == "A safe response."),
    )
    .await;
    assert_eq!(messages, vec![(-500, "A safe response.".to_owned())]);
    let peer_turns: i64 =
        sqlx::query_scalar("SELECT count(*) FROM channel_message_turns WHERE inbound_id=?1")
            .bind(&blocked)
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(peer_turns, 0, "blocked output reached a peer");
    let public = support::eventually(|| async {
        sqlx::query_as::<_, (bool, bool)>("SELECT EXISTS(SELECT 1 FROM telegram_group_dialogue WHERE channel_id=?1 AND instr(text, ?2)>0), EXISTS(SELECT 1 FROM telegram_group_dialogue WHERE channel_id=?1 AND text='A safe response.')")
            .bind(channel_id).bind(FAKE_SECRET).fetch_one(state.pool().as_ref()).await.unwrap()
    }, |(_, safe)| *safe).await;
    assert_eq!(
        public,
        (false, true),
        "public channel dialogue contained the blocked output or omitted the safe reply"
    );
    let leaked_to_peer = support::eventually(
        || async {
            let requests = tg.requests.lock().unwrap();
            requests.iter().rev().find_map(|request| {
                let messages = request["messages"].as_array()?;
                let current = messages.iter().rev().find(|m| m["role"] == "user")?;
                if current_channel_message(current).as_deref() != Some("ordinary follow-up")
                    || !support::text_of(current).contains("seat: member")
                {
                    return None;
                }
                Some(
                    messages
                        .iter()
                        .any(|m| support::text_of(m).contains(FAKE_SECRET)),
                )
            })
        },
        Option::is_some,
    )
    .await;
    assert_eq!(
        leaked_to_peer,
        Some(false),
        "peer did not receive a clean follow-up"
    );
}

#[tokio::test]
async fn paired_dm_writes_and_runs_script_to_send_video() {
    const PROMPT: &str = "download and send my video";
    const VIDEO: &[u8] = b"\x00\x00\x00\x18ftypmp42\x00\xff\x80\x01video-fixture";
    let fixture = support::signed::OwnedServer::start(
        Router::new().route("/video.mp4", get(|| async { VIDEO })),
    )
    .await;
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();

    let command = format!("sh fetch-video.sh '{}/video.mp4'", fixture.base);
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        if !messages
            .iter()
            .any(|message| support::text_of(message).contains(PROMPT))
        {
            return None;
        }
        match messages
            .iter()
            .filter(|message| message["role"] == "tool")
            .count()
        {
            0 => Some(json!({"tool": "bash", "args": {
                "command": "printf '%s\\n' '#!/bin/sh' 'set -eu' 'curl -fsS \"$1\" -o clip.mp4' > fetch-video.sh"
            }})),
            1 => Some(json!({"tool": "bash", "args": {"command": command}})),
            2 => Some(json!({"tool": "channel_send", "args": {
                "media": {"kind": "video", "path": "clip.mp4"}, "text": "Here is your video"
            }})),
            _ => None,
        }
    }));
    *tg.responder.lock().unwrap() = Some(Arc::new(|_| Some("[NO_REPLY]".to_owned())));
    push_dm(&tg, 2, 777, PROMPT);

    let uploads = support::eventually(
        || async { tg.sent_videos.lock().unwrap().clone() },
        |uploads| !uploads.is_empty(),
    )
    .await;
    assert_eq!(uploads.len(), 1, "expected one native video upload");
    let (account, body) = &uploads[0];
    assert_eq!(account, &format!("bot{VALID_TOKEN}"));
    let contains = |needle: &[u8]| body.windows(needle.len()).any(|window| window == needle);
    assert!(contains(b"name=\"chat_id\"\r\n\r\n777\r\n"));
    assert!(contains(b"name=\"caption\"\r\n\r\nHere is your video\r\n"));
    assert!(contains(b"name=\"video\"; filename=\"clip.mp4\""));
    assert!(
        contains(VIDEO),
        "uploaded multipart body did not contain the fixture bytes"
    );
    assert_eq!(
        std::fs::read(rushdino_common::init::work_dir(home.path()).join("clip.mp4")).unwrap(),
        VIDEO
    );
    let completed = support::eventually(
        || async {
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE conversation_id='telegram-dm:' || (SELECT id FROM bots WHERE is_main=1) || ':987654:777' AND state='completed')")
                .fetch_one(state.pool().as_ref()).await.unwrap()
        },
        |done| *done,
    ).await;
    assert!(completed, "paired DM run did not complete");
}

#[tokio::test]
async fn group_member_cannot_run_workspace_command_but_paired_owner_can() {
    let home = tempfile::tempdir().expect("home");
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    let mut joined =
        group_membership_update(2, json!({"status":"left"}), json!({"status":"member"}));
    joined["my_chat_member"]["chat"]["type"] = json!("group");
    tg.updates.lock().unwrap().push(joined);
    wait_for_telegram_cursor(&state, "main", 2).await;
    tg.sent_messages.lock().unwrap().clear();

    let marker = home
        .path()
        .join("agents")
        .join(
            rushdino_common::bot_identity::main_id(state.pool().as_ref())
                .await
                .unwrap(),
        )
        .join("workspace")
        .join("action-review-marker");
    let command = "touch action-review-marker".to_owned();
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        let current = messages.iter().rposition(|message| {
            message["role"] == "user"
                && current_channel_message(message)
                    .is_some_and(|text| text == "workspace action probe")
        })?;
        if messages[current + 1..]
            .iter()
            .any(|message| message["role"] == "tool")
        {
            None
        } else {
            Some(json!({"tool": "bash", "args": {"command": command}}))
        }
    }));
    *tg.responder.lock().unwrap() = Some(Arc::new(|_| Some("Public reply.".to_owned())));

    for (update, message, sender, forward, should_execute) in [
        (3, 101, 55, false, false),
        (4, 102, 777, true, false),
        (5, 103, 777, false, true),
    ] {
        let mut inbound = group_update(
            update,
            message,
            json!({"id": sender, "is_bot": false}),
            "workspace action probe",
        );
        if forward {
            inbound["message"]["forward_origin"] =
                json!({"type":"hidden_user","sender_user_name":"Other","date":1});
        }
        tg.requests.lock().unwrap().clear();
        tg.updates.lock().unwrap().push(inbound);
        let completed = support::eventually(|| async {
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM channel_message_turns t JOIN channel_messages m ON m.id=t.inbound_id JOIN bot_messages a ON a.id=t.agent_message_id WHERE m.platform_message_id=?1 AND a.state='processed')")
                .bind(message.to_string()).fetch_one(state.pool().as_ref()).await.unwrap()
        }, |done| *done).await;
        assert!(completed, "turn for sender {sender} did not complete");
        let catalogs = tools_offered(&tg, "workspace action probe");
        assert!(!catalogs.is_empty());
        for names in catalogs {
            assert!(names.iter().any(|n| n == "read"));
            for private in ["bash", "manage_bots"] {
                assert_eq!(
                    names.iter().any(|n| n == private),
                    should_execute,
                    "{names:?}"
                );
            }
            assert!(!names.iter().any(|n| matches!(
                n.as_str(),
                "routines" | "channel_roles" | "space" | "browser_user"
            )));
        }
        let requests = tg.requests.lock().unwrap().clone();
        let memory = requests
            .iter()
            .flat_map(|r| r["tools"].as_array().into_iter().flatten())
            .find(|t| t["function"]["name"] == "memory")
            .expect("conversation memory");
        assert_eq!(
            memory["function"]["parameters"]["properties"]["action"]["enum"],
            json!(["search", "save", "update", "forget"])
        );
        assert!(!memory.to_string().contains("remember_instruction"));
        let send = requests
            .iter()
            .flat_map(|r| r["tools"].as_array().into_iter().flatten())
            .find(|t| t["function"]["name"] == "channel_send")
            .expect("current chat delivery");
        let fields = send["function"]["parameters"]["properties"]
            .as_object()
            .unwrap();
        for key in ["pin_message_id", "unpin_message_id"] {
            assert_eq!(fields.contains_key(key), should_execute, "{key}");
        }
        assert!(!fields.contains_key("list_channels"));
        assert!(!fields.contains_key("channel_id"));
        assert_eq!(
            marker.exists(),
            should_execute,
            "workspace handler execution for sender {sender}"
        );
    }
    let replies = support::eventually(
        || async { tg.sent_messages.lock().unwrap().clone() },
        |sent| {
            sent.iter()
                .filter(|(chat, text)| *chat == -500 && text == "Public reply.")
                .count()
                == 3
        },
    )
    .await;
    assert_eq!(
        replies
            .iter()
            .filter(|(chat, text)| *chat == -500 && text == "Public reply.")
            .count(),
        3
    );
}

#[tokio::test]
async fn own_profile_avatar_updates_silently_from_workspace() {
    const PROMPT: &str = "refresh your public identity";
    let home = tempfile::tempdir().unwrap();
    let (api, state, tg, _server, _llm, _tg_server) = start_env(home.path()).await;
    pair_dm(&api, &tg, "main", 1, 777).await;
    wait_for_telegram_cursor(&state, "main", 1).await;
    tg.sent_messages.lock().unwrap().clear();
    let work = rushdino_common::init::work_dir(home.path());
    std::fs::create_dir_all(&work).unwrap();
    image::RgbImage::new(16, 8)
        .save(work.join("avatar.png"))
        .unwrap();
    *tg.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let last = body["messages"].as_array()?.last()?;
        if last["role"] == "user" && support::text_of(last).contains(PROMPT) {
            return Some(json!({"tool":"tool_search","args":{"query":"channel_profile"}}));
        }
        (last["role"] == "tool"
            && support::text_of(last).contains("loaded")
            && support::text_of(last).contains("channel_profile"))
        .then(|| {
            json!({
                "tool":"channel_profile","args":{"action":"set_avatar","path":"avatar.png"}
            })
        })
    }));
    desktop_turn(&api, &state, "main", PROMPT).await;
    assert!(tools_offered(&tg, PROMPT)
        .iter()
        .flatten()
        .all(|t| t != "channel_profile"));
    assert!(tools_offered(&tg, "loaded")
        .iter()
        .flatten()
        .any(|t| t == "channel_profile"));
    let photos = tg.profile_photos.lock().unwrap();
    assert_eq!(photos.len(), 1);
    let (own, body) = &photos[0];
    assert!(own);
    let start = body.windows(3).position(|w| w == [255, 216, 255]).unwrap();
    let photo = image::load_from_memory(&body[start..]).unwrap();
    assert_eq!((photo.width(), photo.height()), (640, 640));
    assert!(tg.sent_messages.lock().unwrap().is_empty());
    assert!(tg.sent_photos.lock().unwrap().is_empty());
}
