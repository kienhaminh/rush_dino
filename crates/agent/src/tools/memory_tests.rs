use super::*;
use crate::runtime_context::{with_tool_execution_context, ToolExecutionContext};

#[tokio::test]
async fn memory_tool_searches_memory_and_blocks_background_inbox() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    let memory = Arc::new(MemoryManager::new(dir.path().to_path_buf()));
    std::fs::create_dir_all(dir.path().join("memory")).unwrap();
    std::fs::write(
        dir.path().join("memory/notes.md"),
        "alpha_recall_marker lives here\n",
    )
    .unwrap();
    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        dir.path().join("agents"),
    ));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let tool = MemoryTool::new(memory, pool, None, store, agent_manager);

    let res = tool
        .execute(json!({
            "action": "search_memory",
            "query": "alpha_recall_marker"
        }))
        .await
        .unwrap();
    assert!(res.contains("alpha_recall_marker"), "{res}");

    let bg_err = with_tool_execution_context(
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            turn: Turn::Background,
            ..Default::default()
        },
        tool.execute(json!({ "action": "inbox" })),
    )
    .await
    .unwrap_err();
    assert!(bg_err.to_string().contains("no inbox"));
}
