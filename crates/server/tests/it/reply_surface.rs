//! Main runs tell the model where the reply is read: a wide chat for the Mac
//! app and web, plain sentences for a direct Telegram chat, nothing extra for
//! a Telegram group. The hint is fixed per conversation, so the system prefix
//! is byte-identical turn to turn.

use rushdino_agent::reply_surface::{TELEGRAM_CHAT_HINT, WIDE_CHAT_HINT};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

const DIRECT: &str = "reply-surface-telegram-direct";
const GROUP: &str = "reply-surface-telegram-group";

async fn insert_telegram_conversation(pool: &SqlitePool, id: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) \
         VALUES (?1,?1,'user','local','telegram',?2,?2)",
    )
    .bind(id)
    .bind(&now)
    .execute(pool)
    .await
    .expect("insert Telegram conversation");
}

async fn seed_telegram(pool: &SqlitePool) {
    let now = chrono::Utc::now().to_rfc3339();
    insert_telegram_conversation(pool, DIRECT).await;
    sqlx::query(
        "INSERT INTO telegram_chat_bindings (bot_id,chat_id,user_id,conversation_id,created_at) \
         VALUES (1,501,501,?1,?2)",
    )
    .bind(DIRECT)
    .bind(&now)
    .execute(pool)
    .await
    .expect("bind direct Telegram chat");
    insert_telegram_conversation(pool, GROUP).await;
    sqlx::query(
        "INSERT INTO telegram_group_bindings (bot_id,chat_id,thread_id,conversation_id,title,created_at) \
         VALUES (1,-502,0,?1,'Group',?2)",
    )
    .bind(GROUP)
    .bind(&now)
    .execute(pool)
    .await
    .expect("bind Telegram group");
}

/// Runs one turn and returns the system context the provider received.
async fn turn(h: &ToolHarness, conversation_id: &str, message: &str) -> String {
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"conversationId": conversation_id, "message": message}),
        )
        .await;
    let run_id = run["id"]
        .as_str()
        .unwrap_or_else(|| panic!("run id: {run}"));
    let done = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let request = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|m| m["role"] == "user" && m["content"] == message)
            })
        })
        .cloned()
        .unwrap_or_else(|| panic!("no provider request for {message:?}"));
    request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .filter(|m| m["role"] == "system" || m["role"] == "developer")
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_runs_shape_replies_for_the_surface_they_land_on() {
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    seed_telegram(h.state.pool().as_ref()).await;

    let desktop = turn(&h, "desktop", "how did p95 latency move this week").await;
    assert!(desktop.contains(WIDE_CHAT_HINT), "{desktop}");
    assert!(!desktop.contains(TELEGRAM_CHAT_HINT));

    let direct = turn(&h, DIRECT, "is the release ready").await;
    assert!(direct.contains(TELEGRAM_CHAT_HINT), "{direct}");
    assert!(!direct.contains(WIDE_CHAT_HINT));

    let group = turn(&h, GROUP, "@rushdino_bot what changed today").await;
    assert!(!group.contains(TELEGRAM_CHAT_HINT), "{group}");
    assert!(!group.contains(WIDE_CHAT_HINT));

    let desktop_again = turn(&h, "desktop", "and the week before").await;
    assert_eq!(desktop_again, desktop, "desktop system prefix changed");
    let direct_again = turn(&h, DIRECT, "anything blocking it").await;
    assert_eq!(direct_again, direct, "Telegram system prefix changed");

    let artifact: Value = json!({
        "desktop": desktop,
        "telegramDirect": direct,
        "telegramGroup": group,
    });
    write_artifact("reply_surface_prompts.json", &artifact);
    h.stop().await;
}
