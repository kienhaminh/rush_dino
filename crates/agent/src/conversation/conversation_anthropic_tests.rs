use super::*;
use rushdino_common::models::Role;
use serde_json::json;

#[tokio::test]
async fn native_blocks_survive_storage_reload_and_checkpoint_without_entering_display_feed() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("messages.db"))
            .await
            .unwrap(),
    );
    let manager = ConversationManager::new(pool.clone());
    manager
        .create_conversation_with_id("native-history", "Native history")
        .await
        .unwrap();
    let blocks = vec![
        json!({"type":"thinking","thinking":"","signature":"opaque"}),
        json!({"type":"redacted_thinking","data":"encrypted"}),
        json!({"type":"tool_use","id":"lookup-1","name":"Read","input":{"path":"fixture"}}),
    ];
    let mut message = Message::new("assistant-native", Role::Assistant, "");
    message.anthropic_content = Some(blocks.clone());
    message.tool_calls = Some(vec![rushdino_common::models::ToolCall {
        id: "lookup-1".into(),
        name: "read".into(),
        arguments: json!({"path":"fixture"}),
    }]);
    manager
        .save_message("native-history", &message)
        .await
        .unwrap();
    manager
        .save_message(
            "native-history",
            &Message::new("lookup-1", Role::Tool, "tool result"),
        )
        .await
        .unwrap();
    drop(manager);
    let manager = ConversationManager::new(pool);
    let messages = manager.get_messages("native-history").await.unwrap();
    assert_eq!(messages[0].anthropic_content.as_ref().unwrap(), &blocks);
    assert_eq!(
        messages[0].tool_calls.as_ref().unwrap()[0].id,
        messages[1].id
    );
    let checkpoint = serde_json::to_vec(&messages).unwrap();
    let resumed: Vec<Message> = serde_json::from_slice(&checkpoint).unwrap();
    assert_eq!(resumed[0].anthropic_content.as_ref().unwrap(), &blocks);
    assert_eq!(
        manager
            .messages_from("native-history", "assistant-native")
            .await
            .unwrap()
            .unwrap()[0]
            .anthropic_content
            .as_ref()
            .unwrap(),
        &blocks
    );
    let display = manager.display_messages("native-history").await.unwrap();
    assert!(display
        .iter()
        .all(|message| message.anthropic_content.is_none()));
}
