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
    let tool = MemorySearchTool::new(
        Arc::new(MemoryManager::new(home.path().to_path_buf())),
        ObservationStore::new(Arc::new(pool)),
        None,
    );
    let output = tool
        .execute(json!({"query": "tabs"}))
        .await
        .expect("search");
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(output["results"][0]["path"], "MEMORY.md", "{output}");
    assert_eq!(output["observations"], json!([]), "{output}");
}
