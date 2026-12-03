use super::*;
use crate::{runtime_context::ToolExecutionContext, tool_contract::Tool};

#[tokio::test]
async fn team_tasks_tool_creates_updates_and_dispatches_in_process() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    agent_manager
        .save(&crate::agent_manager::default_main_template())
        .unwrap();
    let mut scout = crate::agent_manager::default_main_template();
    scout.name = "scout".to_owned();
    agent_manager.save(&scout).unwrap();

    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = TeamTasksTool::new(pool, store.clone(), agent_manager);

    let ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        mission_id: Some("mission-tasks".to_owned()),
        ..Default::default()
    };

    let created_raw = tool
        .execute_with_context(
            &ctx,
            json!({
                "action": "create",
                "title": "Audit tools",
                "assigned_agent": "scout",
                "expected_proof": "test output"
            }),
        )
        .await
        .unwrap();
    let created: Value = serde_json::from_str(&created_raw).unwrap();
    assert_eq!(created["createdBy"], "main");
    let task_id = created["id"].as_str().unwrap().to_owned();

    let dispatched_raw = tool
        .execute_with_context(
            &ctx,
            json!({
                "action": "dispatch",
                "id": task_id
            }),
        )
        .await
        .unwrap();
    let dispatched: Value = serde_json::from_str(&dispatched_raw).unwrap();
    assert_eq!(dispatched["task"]["status"], "in_progress");
    let inbox = store.inbox("scout", true).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].mission_id.as_deref(), Some("mission-tasks"));
}
