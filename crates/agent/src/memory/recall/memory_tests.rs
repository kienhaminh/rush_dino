//! Failure modes: a bot that misses a note another bot took, notes reaching an outside chat, or
//! a source that cannot be read hiding the notes that match.
use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::*;
use crate::runtime_context::ToolExecutionContext;

async fn record(pool: &SqlitePool, id: &str, owner: &str, text: &str) {
    sqlx::query(
        "INSERT INTO memory_lessons (id,owner,content,provenance,updated_at) \
         VALUES (?1,?3,?2,'bot','now')",
    )
    .bind(id)
    .bind(text)
    .bind(owner)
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
async fn every_bot_finds_every_note() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "main-note", "main", "We deploy on Fridays.").await;
    record(&pool, "scout-note", "scout", "Scout checks deploy logs.").await;
    let tool = MemoryRecall::new(pool);
    for (actor, mission) in [("", None), ("scout", Some("m1")), ("builder", None)] {
        let turn = ToolExecutionContext {
            actor_id: actor.into(),
            mission_id: mission.map(str::to_owned),
            ..Default::default()
        };
        assert_eq!(
            found_ids(&tool, Some(turn)).await,
            ["main-note", "scout-note"]
        );
    }
}

#[tokio::test]
async fn notes_survive_unreadable_instructions() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "tabs", "main", "The user prefers tabs.").await;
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
    use crate::pinned_instructions::{NewPin, PinnedInstructions, TrustedPinSource};

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "private-memory", "main", "deploy workspace secret").await;
    PinnedInstructions::new(pool.clone(), 2000)
        .create_from(
            NewPin {
                text: "deploy private pin".into(),
                ..Default::default()
            },
            TrustedPinSource {
                bot_id: "main".into(),
                message_id: "request".into(),
                conversation_id: "chat".into(),
            },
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
