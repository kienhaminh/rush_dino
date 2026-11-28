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
    tg.sent_messages.lock().unwrap().push((chat_id, text));
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "result": { "message_id": 1 } })),
    )
}

async fn start_env(home: &Path) -> (Signed, rushdino_server::AppState, Arc<MockTelegramState>, support::signed::OwnedServer, support::signed::OwnedServer, support::signed::OwnedServer) {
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
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.chat_model_choice = Some(support::chat_on("offline", "gpt-6.1-terra"));
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        profiles: [(
            "offline".to_owned(),
            ProfileSecrets {
                api_key: Some("test-provider-key".to_owned()),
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
        saved_creds.telegram_bot_tokens.get("main").map(String::as_str),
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
