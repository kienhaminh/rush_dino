//! Failure modes: one bot's or one project's notes reaching another turn, or a source that
//! cannot be read hiding the notes that match.
use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::*;
use crate::runtime_context::ToolExecutionContext;

async fn record(pool: &SqlitePool, id: &str, memory_scope: &str, text: &str) {
    sqlx::query(
        "INSERT INTO memory_lessons (id,scope,owner,content,provenance,updated_at) \
         VALUES (?1,?3,'main',?2,'bot','now')",
    )
    .bind(id)
    .bind(text)
    .bind(memory_scope)
    .execute(pool)
    .await
    .unwrap();
}

async fn found_ids(tool: &MemoryRecall, context: Option<ToolExecutionContext>) -> Vec<String> {
    let ctx = context.unwrap_or_default();
    let output = tool.run(&ctx, json!({"query": "deploy"})).await;
    let output: Value = serde_json::from_str(&output.unwrap()).unwrap();
    let mut ids: Vec<String> = output["lessons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn search_returns_only_the_scopes_the_turn_may_recall() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "general", "general", "We deploy on Fridays.").await;
    record(&pool, "scout", "bot:scout", "Scout checks deploy logs.").await;
    record(&pool, "other-bot", "bot:builder", "Builder deploy secret.").await;
    record(&pool, "p1", "space:p1", "P1 deploy uses fly.").await;
    record(&pool, "p2", "space:p2", "P2 deploy uses vercel.").await;
    sqlx::query(
        "INSERT INTO space_bindings (mission_id, folder, space_id) VALUES ('m1','/tmp/x','p1')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let tool = MemoryRecall::new(pool);

    assert_eq!(found_ids(&tool, None).await, ["general"]);
    let scout_on_p1 = ToolExecutionContext {
        actor_id: "scout".into(),
        mission_id: Some("m1".into()),
        ..Default::default()
    };
    assert_eq!(
        found_ids(&tool, Some(scout_on_p1)).await,
        ["general", "p1", "scout"]
    );
    let main_elsewhere = ToolExecutionContext {
        actor_id: "main".into(),
        mission_id: Some("chat-mission".into()),
        ..Default::default()
    };
    assert_eq!(found_ids(&tool, Some(main_elsewhere)).await, ["general"]);
}

#[tokio::test]
async fn notes_survive_unreadable_instructions() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "tabs", "general", "The user prefers tabs.").await;
    sqlx::query("ALTER TABLE pinned_instructions RENAME COLUMN source_message_id TO moved")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let output = MemoryRecall::new(pool)
        .run(&ToolExecutionContext::default(), json!({"query": "tabs"}))
        .await
        .expect("search");
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(output["lessons"][0]["id"], "tabs", "{output}");
    assert_eq!(output["errors"], json!(["instructions"]), "{output}");
}

#[tokio::test]
async fn operator_search_is_unavailable_in_channels() {
    use crate::pinned_instructions::{NewPin, PinScope, PinnedInstructions, TrustedPinSource};

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(
        &pool,
        "private-memory",
        "general",
        "deploy workspace secret",
    )
    .await;
    PinnedInstructions::new(pool.clone(), 2000)
        .create_scoped(
            NewPin {
                text: "deploy private pin".into(),
                ..Default::default()
            },
            TrustedPinSource {
                bot_id: "main".into(),
                message_id: "request".into(),
                conversation_id: "chat".into(),
            },
            PinScope::Personal("main".into()),
        )
        .await
        .unwrap();
    let recall = MemoryRecall::new(pool);
    let home = ToolExecutionContext {
        actor_id: "main".into(),
        ..Default::default()
    };
    let result: Value =
        serde_json::from_str(&recall.run(&home, json!({"query":"deploy"})).await.unwrap()).unwrap();
    assert_eq!(result["instructions"][0]["text"], "deploy private pin");
    let channel = ToolExecutionContext {
        conversation_id: Some("channel-public".into()),
        ..home
    };
    assert!(recall
        .run(&channel, json!({"query":"deploy"}))
        .await
        .is_err());
}

#[tokio::test]
async fn search_memory_falls_back_to_conversation_space() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query(
        "INSERT INTO spaces (id, name, path, created_at, updated_at) \
         VALUES ('sp-alpha', 'Alpha', '/tmp/alpha', 'now', 'now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO conversations (id, title, kind, source, created_at, updated_at) \
         VALUES ('chat-sp', 'Alpha chat', 'user', 'desktop', 'now', 'now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id, created_at, updated_at) \
         VALUES ('sf-alpha', 'sp-alpha', 'spec.md', 'chat-sp', 'm-sp-alpha', 'now', 'now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    record(
        &pool,
        "alpha-mem",
        "space:sp-alpha",
        "Alpha deploy uses blue-green.",
    )
    .await;

    let recall = MemoryRecall::new(pool);
    let ctx = ToolExecutionContext {
        actor_id: "main".into(),
        conversation_id: Some("chat-sp".into()),
        mission_id: None,
        ..Default::default()
    };
    let out: Value =
        serde_json::from_str(&recall.run(&ctx, json!({"query": "deploy"})).await.unwrap()).unwrap();
    assert_eq!(out["lessons"][0]["id"], "alpha-mem", "{out}");
}
