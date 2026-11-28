use std::sync::Arc;

use rushdino_agent::{tool_registry::Tool, AgentRuntime};
use rushdino_space::SpaceLedger;
use serde_json::{json, Value};

use super::BuildSpaceTool;

#[tokio::test]
async fn build_space_tool_schema_and_roundtrip_work() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db_path).await.unwrap());
    let spaces_dir = dir.path().join("spaces");
    let (pkg, _) = rushdino_space::install_package_from_source("builtin:build", &spaces_dir)
        .await
        .unwrap();
    let ledger = SpaceLedger::new((*pool).clone(), &db_path, vec![Arc::new(pkg)])
        .await
        .unwrap();
    ledger.install("build").await.unwrap();

    let runtime = Arc::new(AgentRuntime::new(pool.clone()));
    let tool = BuildSpaceTool::new(pool.clone(), runtime);
    assert_eq!(tool.name(), "build_space");
    let params = tool.parameters();
    let props = params["properties"].as_object().unwrap();
    assert!(props.contains_key("repo_id"));
    assert!(!props.contains_key("trashed"));
    assert!(!props.contains_key("project_id"));

    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    sqlx::query(
        "INSERT INTO build_repos (id, name, path, default_branch, created_at, updated_at) \
         VALUES ('r1', 'demo', ?1, 'main', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(repo_dir.to_string_lossy().as_ref())
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, conversation_id, mission_id, status, summary, created_at, updated_at) \
         VALUES ('s1', 'Init', 'r1', ?1, 'main', 'c1', 'm1', 'intake', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(repo_dir.to_string_lossy().as_ref())
    .execute(pool.as_ref())
    .await
    .unwrap();

    let repos: Value =
        serde_json::from_str(&tool.execute(json!({ "action": "list_repos" })).await.unwrap())
            .unwrap();
    assert_eq!(repos["items"][0]["id"], "r1");

    let updated: Value = serde_json::from_str(
        &tool
            .execute(json!({
                "action": "update_session",
                "id": "s1",
                "status": "building",
                "summary": "Working"
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(updated["status"], "building");
    assert_eq!(updated["summary"], "Working");

    let sessions: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "list_sessions", "repo_id": "r1" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(sessions["items"][0]["id"], "s1");

    let err = tool
        .execute(json!({ "action": "bogus" }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("unknown build action"));
}
