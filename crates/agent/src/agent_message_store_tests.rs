use super::{inbox_conversation_id, inbox_queue_key, origin_of_conversation};

#[test]
fn a_message_queues_per_teammate_and_origin_conversation() {
    assert_eq!(inbox_queue_key("ankylo", Some("desktop")), "ankylo@desktop");
    assert_eq!(inbox_queue_key("ankylo", Some("chat-7")), "ankylo@chat-7");
    // Without an origin (the HTTP route, a legacy row) the teammate keeps one queue.
    assert_eq!(inbox_queue_key("ankylo", None), "ankylo");
}

#[test]
fn a_reply_from_an_inbox_turn_keeps_the_conversation_the_work_came_from() {
    assert_eq!(origin_of_conversation(Some("desktop")), Some("desktop"));
    assert_eq!(
        origin_of_conversation(Some("inbox-rex@desktop")),
        Some("desktop")
    );
    assert_eq!(origin_of_conversation(Some("inbox-rex")), None);
    assert_eq!(origin_of_conversation(None), None);
}

#[test]
fn each_queue_has_its_own_inbox_conversation() {
    assert_eq!(
        inbox_conversation_id("Ankylo", "Ankylo@desktop"),
        "inbox-ankylo@desktop"
    );
    assert_eq!(inbox_conversation_id("Ankylo", "Ankylo"), "inbox-ankylo");
    assert_eq!(
        inbox_conversation_id("Code Reviewer", "Code Reviewer"),
        "inbox-code-reviewer"
    );
}

#[tokio::test]
async fn messages_to_one_teammate_from_two_conversations_land_in_two_queues() {
    use crate::tools::bash::{with_tool_execution_context, ToolExecutionContext};

    let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let pool = std::sync::Arc::new(pool);
    let store = super::AgentMessageStore::new(pool.clone());
    let context = |conversation: &str| ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some(conversation.into()),
        run_id: None,
        delegation_depth: 0,
        turn: crate::caller::Turn::Agent,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    };
    for conversation in ["desktop", "chat-7"] {
        with_tool_execution_context(
            context(conversation),
            store.send(
                "main",
                "ankylo",
                "fix it",
                super::AgentMessageState::Pending,
                None,
            ),
        )
        .await
        .unwrap();
    }
    let mut keys: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT queue_key FROM agent_messages WHERE to_agent='ankylo'")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    keys.sort();
    assert_eq!(keys, ["ankylo@chat-7", "ankylo@desktop"]);
}
