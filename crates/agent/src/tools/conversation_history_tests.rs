use super::*;
use crate::tools::bash::{with_tool_execution_context, ToolExecutionContext};

fn context(id: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: None,
        conversation_id: Some(id.into()),
        run_id: Some("run".into()),
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

#[tokio::test]
async fn recall_is_read_only_attributed_and_external_sources_are_scoped() {
    let pool = Arc::new(
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) VALUES ('telegram-chat','Telegram','2026-09-25T00:00:00Z','2026-09-25T00:00:00Z','user','local','telegram')").execute(pool.as_ref()).await.unwrap();
    for (id, conversation, content) in [
        ("m1", "desktop", "Research result desktop"),
        ("m2", "telegram-chat", "Research result Telegram"),
    ] {
        sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,'2026-09-25T00:00:00Z')").bind(id).bind(conversation).bind(content).execute(pool.as_ref()).await.unwrap();
    }
    let tool = ConversationHistoryTool::new(pool.clone());
    let local = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"Research result"})),
    )
    .await
    .unwrap();
    let local: Value = serde_json::from_str(&local).unwrap();
    assert_eq!(local["items"].as_array().unwrap().len(), 2);
    assert!(local["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["source"] == "telegram" && v["messageId"] == "m2"));
    let external = with_tool_execution_context(
        context("telegram-chat"),
        tool.execute(json!({"action":"search","query":"Research result"})),
    )
    .await
    .unwrap();
    let external: Value = serde_json::from_str(&external).unwrap();
    assert_eq!(external["items"].as_array().unwrap().len(), 1);
    assert!(with_tool_execution_context(
        context("telegram-chat"),
        tool.execute(json!({"action":"read","conversationId":"desktop"}))
    )
    .await
    .is_err());
    let page = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"Research result","limit":1})),
    )
    .await
    .unwrap();
    let page: Value = serde_json::from_str(&page).unwrap();
    let next = with_tool_execution_context(
        context("desktop"),
        tool.execute(json!({"action":"search","query":"Research result","limit":1,"before":page["nextBefore"]})),
    ).await.unwrap();
    let next: Value = serde_json::from_str(&next).unwrap();
    assert_eq!(next["items"].as_array().unwrap().len(), 1);
    assert_ne!(
        next["items"][0]["messageId"], page["items"][0]["messageId"],
        "equal timestamps must not lose or repeat messages"
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(count, 2);
}
