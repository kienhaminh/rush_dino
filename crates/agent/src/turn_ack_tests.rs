use std::sync::Arc;

use rushdino_common::models::{Message, Role, ToolCall};
use sqlx::SqlitePool;

use super::*;

fn call(name: &str) -> ToolCall {
    ToolCall {
        id: format!("call-{name}"),
        name: name.to_owned(),
        arguments: serde_json::json!({}),
    }
}

fn step(id: &str, tool: &str, content: &str) -> Message {
    Message {
        tool_calls: Some(vec![call(tool)]),
        ..Message::new(id.to_owned(), Role::Assistant, content.to_owned())
    }
}

async fn turn() -> TurnAck {
    let pool = SqlitePool::connect(":memory:").await.expect("memory db");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("run migrations");
    let manager = Arc::new(ConversationManager::new(Arc::new(pool)));
    manager
        .create_conversation_with_id("conv-ack", "Dino")
        .await
        .expect("create conversation");
    TurnAck::new(manager, "conv-ack".to_owned(), None)
}

async fn stored(ack: &TurnAck) -> Vec<Message> {
    ack.conversation
        .get_messages("conv-ack")
        .await
        .expect("messages")
}

#[tokio::test]
async fn the_first_tool_step_reaches_the_chat_before_the_turn_ends() {
    let ack = turn().await;
    ack.acknowledge(&step("s1", "web_search", "Để mình tìm trên web nhé."), "")
        .await
        .expect("acknowledge");

    let messages = stored(&ack).await;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].content, "Để mình tìm trên web nhé.");
    assert!(messages[0].tool_calls.is_some());
}

#[tokio::test]
async fn silent_tool_discovery_is_not_shown_and_a_turn_acknowledges_once() {
    let ack = turn().await;
    ack.acknowledge(&step("s1", "tool_search", ""), "")
        .await
        .expect("discovery");
    assert!(stored(&ack).await.is_empty());

    ack.acknowledge(&step("s2", "web_search", ""), "")
        .await
        .expect("silent step");
    ack.acknowledge(&step("s3", "web_fetch", "Mình đọc trang này."), "")
        .await
        .expect("later step");
    assert!(stored(&ack).await.is_empty());
}

#[tokio::test]
async fn text_written_with_tool_discovery_is_the_acknowledgement() {
    let ack = turn().await;
    ack.acknowledge(
        &step("s1", "tool_search", "Để mình tìm nhé. Rồi mình tóm tắt."),
        "",
    )
    .await
    .expect("discovery");
    ack.acknowledge(&step("s2", "web_fetch", "Mình đọc trang này."), "")
        .await
        .expect("later step");

    let messages = stored(&ack).await;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].content, "Để mình tìm nhé. Rồi mình tóm tắt.");
}

#[tokio::test]
async fn a_written_reply_fills_a_step_the_turn_already_saved_empty() {
    let ack = turn().await;
    let silent = step("s1", "web_search", "");
    ack.conversation
        .save_message("conv-ack", &silent)
        .await
        .expect("save step");
    save_step(&ack.conversation, "conv-ack", &silent, "Để mình tìm nhé.")
        .await
        .expect("fill step");

    let messages = stored(&ack).await;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].content, "Để mình tìm nhé.");
}

#[tokio::test]
async fn text_dino_already_wrote_is_never_replaced() {
    let ack = turn().await;
    let spoken = step("s1", "web_search", "Mình xem ngay.");
    ack.conversation
        .save_message("conv-ack", &spoken)
        .await
        .expect("save step");
    save_step(&ack.conversation, "conv-ack", &spoken, "Để mình tìm nhé.")
        .await
        .expect("save step again");

    assert_eq!(stored(&ack).await[0].content, "Mình xem ngay.");
}

#[tokio::test]
async fn a_failed_turn_leaves_no_tool_call_without_results() {
    let ack = turn().await;
    ack.acknowledge(&step("s1", "web_search", "Để mình tìm nhé."), "")
        .await
        .expect("acknowledge");
    ack.retract().await.expect("retract");
    assert!(stored(&ack).await.is_empty());
}

#[test]
fn the_prompt_includes_the_request_and_lists_planned_tools_except_discovery() {
    let request = "Tìm trên web xem Node.js 24 có gì mới";
    let cases: [(&str, Vec<ToolCall>, Option<&str>); 2] = [
        (
            "discovery and a planned tool",
            vec![call("tool_search"), call("web_search")],
            Some("these tools: web_search."),
        ),
        ("discovery alone", vec![call("tool_search")], None),
    ];
    for (label, calls, listed) in cases {
        let prompt = ack_prompt(request, &calls);
        assert!(prompt.contains(request), "{label}");
        match listed {
            Some(listed) => assert!(prompt.contains(listed), "{label}"),
            None => assert!(!prompt.contains("these tools"), "{label}"),
        }
    }
}

#[test]
fn clean_ack_keeps_one_short_unquoted_first_sentence() {
    let cases: [(&str, &str, Option<&str>); 5] = [
        (
            "quoted, two lines",
            "\"Để mình tìm trên web nhé.\"\nRồi mình tóm tắt.",
            Some("Để mình tìm trên web nhé."),
        ),
        ("blank", "  \n ", None),
        (
            "no space after the first sentence",
            "Để mình tìm điểm mới của Go 1.25 nhé.Theo ghi chú phát hành, Go 1.25",
            Some("Để mình tìm điểm mới của Go 1.25 nhé."),
        ),
        (
            "two sentences",
            "Let me check. Then I will summarise.",
            Some("Let me check."),
        ),
        (
            "no closing punctuation",
            "Mình xem Node.js 24 ngay",
            Some("Mình xem Node.js 24 ngay"),
        ),
    ];
    for (label, raw, expected) in cases {
        assert_eq!(clean_ack(raw), expected.map(str::to_owned), "{label}");
    }
    assert!(
        clean_ack(&"a".repeat(MAX_ACK_CHARS * 2))
            .is_some_and(|ack| ack.chars().count() <= MAX_ACK_CHARS + 1),
        "long reply"
    );
}
