use std::{collections::BTreeSet, sync::Arc};

use rushdino_common::db;
use rushdino_space::{
    checked_main_tools, checked_screens, checked_skills, checked_teammates, SpaceLedger,
};
use serde_json::{json, Value};

use crate::CodingSpace;

async fn setup() -> (tempfile::TempDir, sqlx::SqlitePool, SpaceLedger) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data.db");
    let pool = db::open_and_migrate(&db_path).await.unwrap();
    let ledger = SpaceLedger::new(pool.clone(), &db_path, vec![Arc::new(CodingSpace::new())])
        .await
        .unwrap();
    (dir, pool, ledger)
}

async fn schema_names(pool: &sqlx::SqlitePool) -> BTreeSet<String> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    rows.into_iter().collect()
}

#[tokio::test]
async fn coding_space_installs_queries_cleanly_and_uninstalls_without_orphans() {
    let (_dir, pool, ledger) = setup().await;
    let baseline = schema_names(&pool).await;
    assert!(!baseline.iter().any(|name| name.starts_with("coding_")));

    ledger.install("coding").await.unwrap();
    let after_install = schema_names(&pool).await;
    for expected in [
        "coding_repos",
        "coding_work_items",
        "coding_runs",
        "coding_work_items_repo_status_idx",
        "coding_runs_work_item_idx",
    ] {
        assert!(after_install.contains(expected), "missing {expected}");
    }

    sqlx::query(
        "INSERT INTO coding_repos (id, name, path, default_branch, description)
         VALUES ('repo-1', 'rushdino', '/tmp/rushdino', 'dev', 'Main repo')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO coding_work_items (id, repo_id, title, description, status, priority, assigned_agent, branch_name)
         VALUES ('task-1', 'repo-1', 'Extend Space contract', 'Add teammates and skills', 'in_progress', 'high', 'coding-builder', 'feat/space-coding')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO coding_runs (id, work_item_id, agent_id, status, summary, verification_output)
         VALUES ('run-1', 'task-1', 'coding-builder', 'succeeded', 'Implemented trait', 'cargo test ok')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let reader = ledger.reader().await.unwrap();
    let space = CodingSpace::new();
    let tools = checked_main_tools(&space, reader).unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool.name()).collect();
    assert_eq!(
        names,
        [
            "coding_list_repos",
            "coding_list_tasks",
            "coding_get_task",
            "coding_list_runs",
        ]
    );

    let repos: Value = serde_json::from_str(&tools[0].execute(json!({})).await.unwrap()).unwrap();
    assert_eq!(repos["repos"].as_array().unwrap().len(), 1);
    assert_eq!(repos["repos"][0]["name"], "rushdino");

    let tasks: Value = serde_json::from_str(
        &tools[1]
            .execute(json!({ "repo_id": "repo-1", "status": "in_progress" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(tasks["tasks"][0]["id"], "task-1");

    let detail: Value =
        serde_json::from_str(&tools[2].execute(json!({ "id": "task-1" })).await.unwrap()).unwrap();
    assert_eq!(detail["task"]["title"], "Extend Space contract");
    assert_eq!(detail["runs"].as_array().unwrap().len(), 1);
    assert_eq!(detail["runs"][0]["id"], "run-1");

    let runs: Value = serde_json::from_str(
        &tools[3]
            .execute(json!({ "work_item_id": "task-1" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    assert_eq!(runs["runs"][0]["agentId"], "coding-builder");

    let backup = ledger.uninstall("coding").await.unwrap();
    assert!(backup.exists(), "backup missing at {}", backup.display());
    assert_eq!(schema_names(&pool).await, baseline);
}

#[test]
fn coding_space_declares_valid_teammates_skill_and_screen() {
    let space = CodingSpace::new();
    let teammates = checked_teammates(&space).unwrap();
    assert_eq!(teammates.len(), 3);
    for teammate in &teammates {
        assert_eq!(teammate.space_owner.as_deref(), Some("coding"));
        assert!(teammate.inbox_enabled);
        assert!(teammate.owns.as_deref().is_some_and(|s| !s.is_empty()));
        assert!(teammate.anti_jobs.as_deref().is_some_and(|s| !s.is_empty()));
        assert!(teammate.oversight.is_some());
        assert!(teammate
            .proof_requirements
            .as_deref()
            .is_some_and(|s| !s.is_empty()));
        assert!(teammate
            .tools
            .as_deref()
            .is_some_and(|t| t.contains("message_agent")));
    }

    let skills = checked_skills(&space).unwrap();
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].name, "coding-workflow");

    let screens = checked_screens(&space).unwrap();
    assert_eq!(screens.len(), 1);
    assert_eq!(screens[0].id, "coding");
    assert_eq!(screens[0].label, "Coding");
    assert_eq!(screens[0].route, "/spaces/coding");
    assert_eq!(screens[0].icon, "code");
}
