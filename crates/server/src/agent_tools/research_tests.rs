use std::sync::Arc;

use rushdino_agent::{background_processes::BackgroundProcesses, tool_registry::Tool, AgentRuntime};
use rushdino_space::SpaceLedger;
use serde_json::{json, Value};

use super::ResearchSpaceTool;

#[tokio::test]
async fn research_space_tool_schema_and_roundtrip_work() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&db_path).await.unwrap());
    let spaces_dir = dir.path().join("spaces");
    let (pkg, _) = rushdino_space::install_package_from_source("builtin:research", &spaces_dir)
        .await
        .unwrap();
    let ledger = SpaceLedger::new((*pool).clone(), &db_path, vec![Arc::new(pkg)])
        .await
        .unwrap();
    ledger.install("research").await.unwrap();

    let runtime = Arc::new(AgentRuntime::new(pool.clone()));
    let bg = BackgroundProcesses::new(dir.path().to_path_buf());
    let tool = ResearchSpaceTool::new(
        crate::spaces::research::ResearchStore::new(pool.clone()),
        runtime,
        bg,
    );
    assert_eq!(tool.name(), "research_space");
    let params = tool.parameters();
    let props = params["properties"].as_object().unwrap();
    assert!(props.contains_key("experiment_id"));
    assert!(!props.contains_key("repo_id"));
    assert!(!props.contains_key("trashed"));

    sqlx::query(
        "INSERT INTO research_projects (id, name, path, default_branch, primary_metric, created_at, updated_at) \
         VALUES ('p1', 'Oversight', '/tmp/p1', 'main', 'success', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO research_experiments (id, project_id, title, hypothesis, command, base_branch, conversation_id, mission_id, status, summary, created_at, updated_at) \
         VALUES ('e1', 'p1', 'Baseline', '', 'echo ok', 'main', 'c1', 'm1', 'planned', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    let projects: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "list_projects" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(projects["items"][0]["id"], "p1");

    let run: Value = serde_json::from_str(
        &tool
            .execute(json!({
                "action": "create_run",
                "experiment_id": "e1",
                "backend": "modal",
                "metrics": { "success": 72.5 },
                "series": [60.0, 72.5]
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(run["backend"], "modal");
    assert_eq!(run["metrics"]["success"], 72.5);

    let err = tool
        .execute(json!({
            "action": "create_run",
            "experiment_id": "e1",
            "metrics": { "bad": "nope" }
        }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("must be a number or null"));

    let run_camel: Value = serde_json::from_str(
        &tool
            .execute(json!({
                "action": "create_run",
                "experiment_id": "e1",
                "sessionsDone": 3,
                "sessionsTotal": 5
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(run_camel["sessionsDone"], 3);
    assert_eq!(run_camel["sessionsTotal"], 5);

    let paper: Value = serde_json::from_str(
        &tool
            .execute(json!({
                "action": "create_paper",
                "project_id": "p1",
                "experiment_id": "e1",
                "title": "Demo Paper"
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    let paper_id = paper["id"].as_str().unwrap();

    let deleted_paper: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "delete_paper", "id": paper_id }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted_paper, json!({ "deleted": true, "id": paper_id }));

    let deleted_exp: Value = serde_json::from_str(
        &tool
            .execute(json!({ "action": "delete_experiment", "id": "e1" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(deleted_exp, json!({ "deleted": true, "id": "e1" }));
}
