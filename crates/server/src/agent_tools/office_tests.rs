use std::sync::Arc;

use rushdino_agent::{runtime_context::ToolExecutionContext, tool_registry::Tool};
use rushdino_space::SpaceLedger;
use serde_json::{json, Value};

use super::OfficeSpaceTool;

#[tokio::test]
async fn office_space_tool_omits_trashed_and_scopes_writer_by_context() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db_path).await.unwrap());
    let spaces_dir = dir.path().join("spaces");
    let (pkg, _) = rushdino_space::install_package_from_source("builtin:office", &spaces_dir)
        .await
        .unwrap();
    let ledger = SpaceLedger::new((*pool).clone(), &db_path, vec![Arc::new(pkg)])
        .await
        .unwrap();
    ledger.install("office").await.unwrap();

    let tool = OfficeSpaceTool::new(crate::spaces::office::OfficeStore::new(pool));
    assert_eq!(tool.name(), "office_space");
    let params = tool.parameters();
    let props = params["properties"].as_object().unwrap();
    assert!(!props.contains_key("trashed"));
    assert!(!props.contains_key("repo_id"));

    let ctx = ToolExecutionContext {
        actor_id: "writer-bot".to_owned(),
        ..Default::default()
    };
    let created: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &ctx,
                json!({
                    "action": "create_page",
                    "title": "Status",
                    "markdown": "# Notes"
                }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(created["createdBy"], "writer-bot");
    assert_eq!(created["trashed"], false);

    // Passing `trashed: true` from a bot must not move the page to Trash.
    let updated: Value = serde_json::from_str(
        &tool
            .execute_with_context(
                &ctx,
                json!({
                    "action": "update_page",
                    "id": created["id"],
                    "title": "Updated",
                    "trashed": true
                }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(updated["title"], "Updated");
    assert_eq!(updated["trashed"], false);
}
