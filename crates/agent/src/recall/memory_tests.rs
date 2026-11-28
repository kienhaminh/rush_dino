//! Failure modes: one bot's or one project's Memory reaching another turn, or an Observation
//! store that cannot be read hiding the records that match.
use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::*;
use crate::runtime_context::{with_tool_execution_context, ToolExecutionContext};

async fn record(pool: &SqlitePool, id: &str, memory_scope: &str, text: &str) {
    sqlx::query(
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at,memory_scope) \
         VALUES (?1,'global','memory',?1,'fact','global','positive',?2,'active','now','now',?3)",
    )
    .bind(id)
    .bind(text)
    .bind(memory_scope)
    .execute(pool)
    .await
    .unwrap();
}

async fn found_ids(tool: &MemoryRecall, context: Option<ToolExecutionContext>) -> Vec<String> {
    let search = tool.run(json!({"query": "deploy"}));
    let output = match context {
        Some(context) => with_tool_execution_context(context, search).await,
        None => search.await,
    };
    let output: Value = serde_json::from_str(&output.unwrap()).unwrap();
    let mut ids: Vec<String> = output["memory"]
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
    record(&pool, "p1", "project:p1", "P1 deploy uses fly.").await;
    record(&pool, "p2", "project:p2", "P2 deploy uses vercel.").await;
    sqlx::query("INSERT INTO mission_folders (mission_id, folder, build_project_id) VALUES ('m1','/tmp/x','p1')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let tool = MemoryRecall::new(ObservationStore::new(pool));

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
async fn records_survive_an_unreadable_observation_store() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "tabs", "general", "The user prefers tabs.").await;
    sqlx::query("DROP TABLE observations")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let tool = MemoryRecall::new(ObservationStore::new(pool));
    let output = tool.run(json!({"query": "tabs"})).await.expect("search");
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(output["memory"][0]["id"], "tabs", "{output}");
    assert_eq!(output["observations"], json!([]), "{output}");
}

/// Failure mode: a search that returns records without their evidence, or leaves out the
/// Observations dreams have not consolidated yet.
#[tokio::test]
async fn memory_search_returns_records_and_unconsolidated_observations() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query(
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,evidence_json,status,created_at,updated_at) \
         VALUES ('g','global','memory','prices','currency','global','positive','The user writes prices in euros.','[\"o1\"]','active','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO observations (id,source_id,provenance,kind,content,evidence_json,created_at) \
         VALUES ('o1','source-1','user','correction','Prices use euros.', \
                 '{\"conversationId\":\"chat-1\",\"messageId\":\"message-1\"}','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let tool = MemoryRecall::new(ObservationStore::new(pool));
    let found: Value =
        serde_json::from_str(&tool.run(json!({"query": "prices"})).await.unwrap()).unwrap();
    assert_eq!(found["memory"][0]["id"], "g", "{found}");
    assert_eq!(found["memory"][0]["evidence"], json!(["o1"]));
    assert_eq!(
        found["observations"][0]["evidence"]["conversationId"],
        "chat-1"
    );
    assert_eq!(
        found["observations"][0]["evidence"]["messageId"],
        "message-1"
    );
    assert_eq!(found["memory"].as_array().unwrap().len(), 1);
}
