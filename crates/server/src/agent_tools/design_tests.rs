use std::sync::Arc;

use rushdino_agent::tool_registry::Tool;
use rushdino_space::SpaceLedger;
use serde_json::{json, Value};

use super::DesignSpaceTool;

#[tokio::test]
async fn design_space_tool_schema_and_reads_work() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db_path).await.unwrap());
    let spaces_dir = dir.path().join("spaces");
    let (pkg, _) = rushdino_space::install_package_from_source("builtin:design", &spaces_dir)
        .await
        .unwrap();
    let ledger = SpaceLedger::new((*pool).clone(), &db_path, vec![Arc::new(pkg)])
        .await
        .unwrap();
    ledger.install("design").await.unwrap();

    let design_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        design_dir.path().join("Hero.svg"),
        "<svg width=\"10\" height=\"10\"/>",
    )
    .unwrap();
    sqlx::query(
        "INSERT INTO design_files (id, name, path, conversation_id, mission_id, created_at, updated_at) \
         VALUES ('d1', 'Landing', ?1, 'c1', 'design-d1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(design_dir.path().to_string_lossy().as_ref())
    .execute(pool.as_ref())
    .await
    .unwrap();

    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let tool = DesignSpaceTool::new(crate::spaces::design::DesignStore::new(pool, data_dir));
    assert_eq!(tool.name(), "design_space");
    assert!(tool.concurrency_safe());
    let params = tool.parameters();
    let props = params["properties"].as_object().unwrap();
    assert!(props.contains_key("path"));
    assert!(!props.contains_key("trashed"));

    let files: Value =
        serde_json::from_str(&tool.execute(json!({ "action": "list_files" })).await.unwrap())
            .unwrap();
    assert_eq!(files["items"][0]["id"], "d1");

    let frame: Value = serde_json::from_str(
        &tool
            .execute(json!({
                "action": "get_frame",
                "id": "d1",
                "path": "Hero.svg"
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(frame["content"].as_str().unwrap().contains("<svg"));
}
