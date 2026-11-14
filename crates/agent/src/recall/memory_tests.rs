//! Failure mode: an Observation store that cannot be read fails the whole search, hiding the
//! memory files that match.
use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::*;

#[tokio::test]
async fn file_results_survive_an_unreadable_observation_store() {
    let home = tempfile::tempdir().expect("home");
    std::fs::write(home.path().join("MEMORY.md"), "The user prefers tabs.\n").unwrap();
    // No migrations: the observations table does not exist, so its query fails.
    let pool = SqlitePool::connect(":memory:").await.expect("sqlite");
    let tool = MemoryRecall::new(
        Arc::new(MemoryManager::new(home.path().to_path_buf())),
        ObservationStore::new(Arc::new(pool)),
        None,
    );
    let output = tool.run(json!({"query": "tabs"})).await.expect("search");
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(output["files"][0]["path"], "MEMORY.md", "{output}");
    assert_eq!(output["observations"], json!([]), "{output}");
}

/// Failure mode: a search that returns records without their evidence, or leaves out the
/// Observations dreams have not consolidated yet.
#[tokio::test]
async fn memory_search_returns_records_and_unconsolidated_observations() {
    let home = tempfile::tempdir().expect("home");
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
    let tool = MemoryRecall::new(
        Arc::new(MemoryManager::new(home.path().to_path_buf())),
        ObservationStore::new(pool),
        None,
    );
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
