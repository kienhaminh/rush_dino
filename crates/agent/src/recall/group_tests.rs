//! Failure modes: a group recalls another group's or the owner's private history; it repeats
//! what the context already carries; it injects unrelated or unbounded history; it shows the raw
//! gateway envelope instead of who said what.
use std::sync::Arc;

use super::*;

async fn test_pool() -> Arc<SqlitePool> {
    let pool = Arc::new(
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    pool
}

async fn insert_conversation(pool: &SqlitePool, id: &str, source: &str, group_chat: Option<i64>) {
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) VALUES (?,?,'2026-09-25T00:00:00Z','2026-09-25T00:00:00Z','user','local',?)")
        .bind(id)
        .bind(id)
        .bind(source)
        .execute(pool)
        .await
        .unwrap();
    if let Some(chat) = group_chat {
        sqlx::query("INSERT INTO telegram_group_bindings (bot_id,chat_id,conversation_id,title,created_at) VALUES (1,?,?,'Group','2026-09-25T00:00:00Z')")
            .bind(chat)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
    }
}

async fn insert_message(
    pool: &SqlitePool,
    id: &str,
    conversation: &str,
    role: &str,
    content: &str,
) {
    sqlx::query(
        "INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,?,?,?)",
    )
    .bind(id)
    .bind(conversation)
    .bind(role)
    .bind(content)
    .bind(format!("2026-09-25T10:{:02}:00Z", id.len()))
    .execute(pool)
    .await
    .unwrap();
}

fn envelope(name: &str, text: &str) -> String {
    serde_json::json!({
        "chat": {"id": -100, "type": "supergroup"},
        "sender": {"id": 7, "name": name, "owner": false},
        "direct_addressed": false,
        "text": text,
    })
    .to_string()
}

#[tokio::test]
async fn a_group_recalls_only_its_own_related_unloaded_history() {
    let pool = test_pool().await;
    insert_conversation(&pool, "group-a", "telegram", Some(-100)).await;
    insert_conversation(&pool, "group-b", "telegram", Some(-200)).await;
    let alice = envelope("Alice", "The launch checklist lives in the orange binder");
    insert_message(&pool, "a1", "group-a", "user", &alice).await;
    insert_message(
        &pool,
        "a22",
        "group-a",
        "assistant",
        "Noted: launch checklist, orange binder",
    )
    .await;
    insert_message(
        &pool,
        "a333",
        "group-a",
        "user",
        &envelope("Bob", "lunch at noon?"),
    )
    .await;
    insert_message(
        &pool,
        "loaded",
        "group-a",
        "user",
        &envelope("Carol", "launch checklist done"),
    )
    .await;
    insert_message(
        &pool,
        "b1",
        "group-b",
        "user",
        &envelope("Eve", "launch checklist is secret"),
    )
    .await;
    insert_message(
        &pool,
        "d1",
        "desktop",
        "user",
        "private launch checklist plans",
    )
    .await;

    let hint = recall(
        &pool,
        "group-a",
        "Where is the launch checklist?",
        &["loaded"],
    )
    .await
    .unwrap()
    .expect("related history is recalled");
    assert!(hint.starts_with("[runtime context — ephemeral]"), "{hint}");
    assert!(
        hint.contains("Alice: \"The launch checklist lives in the orange binder\""),
        "{hint}"
    );
    assert!(
        hint.contains("RushDino: \"Noted: launch checklist, orange binder\""),
        "{hint}"
    );
    for absent in ["lunch", "Carol", "Eve", "secret", "private", "\"sender\""] {
        assert!(!hint.contains(absent), "{absent} leaked into {hint}");
    }

    // Unrelated text, a text of stop words, or a conversation that is not a group recall nothing.
    assert!(recall(&pool, "group-a", "weather tomorrow", &[])
        .await
        .unwrap()
        .is_none());
    assert!(recall(&pool, "group-a", "can you", &[])
        .await
        .unwrap()
        .is_none());
    assert!(recall(&pool, "desktop", "launch checklist", &[])
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_group_recall_is_bounded() {
    let pool = test_pool().await;
    insert_conversation(&pool, "group", "telegram", Some(-100)).await;
    let long = format!("deploy freeze {}", "starts friday ".repeat(40));
    for index in 0..10 {
        let id = "m".repeat(index + 1);
        insert_message(&pool, &id, "group", "user", &envelope("Dan", &long)).await;
    }
    let hint = recall(&pool, "group", "deploy freeze", &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        hint.lines().filter(|line| line.starts_with("- ")).count(),
        MAX_EXCERPTS
    );
    assert!(
        hint.lines().all(|line| line.chars().count() < 220),
        "{hint}"
    );
}
