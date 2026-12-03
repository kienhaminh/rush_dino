use super::*;

#[test]
fn tool_assessment_task_for_a_follow_up_keeps_the_earlier_turns() {
    let messages = vec![
        Message::new("create", Role::User, "Create todo.md with eggs and milk."),
        Message::new("created", Role::Assistant, "Created todo.md."),
        Message::new("follow-up", Role::User, "Add bread to that list."),
    ];

    let task = tool_assessment_task(&messages);

    assert!(task.starts_with("Add bread to that list."));
    assert!(task.contains("User: Create todo.md with eggs and milk."));
    assert!(task.contains("Assistant: Created todo.md."));
}

#[test]
fn build_chat_request_keeps_cross_turn_prefix_byte_identical() {
    let session_ctx = SessionToolContext::new(Vec::new());
    let config = AgentConfig::default();
    let guard = TurnGuard::new(3);

    let sys = Message::new("sys", Role::System, "system prompt");
    let mut user_1 = Message::new("user-1", Role::User, "Inspect the workspace.");
    user_1.created_at = chrono::DateTime::parse_from_rfc3339("2026-03-15T10:30:45Z")
        .expect("valid timestamp")
        .with_timezone(&chrono::Utc);
    let asst_1 = Message::new("asst-1", Role::Assistant, "calling tool");
    let tool_1 = Message::new("tool-1", Role::Tool, "large tool output");

    let exec_ctx = ToolExecutionContext::default();
    // Turn 1 Call 2: sys, user-1, asst-1, tool-1.
    let turn_1_call_2 = build_chat_request(
        vec![sys.clone(), user_1.clone(), asst_1.clone(), tool_1.clone()],
        &session_ctx,
        &config,
        &guard,
        &exec_ctx,
    );

    // Turn 2 Call 1: persisted Turn 1 messages + new user-2 (no ephemeral clock removed).
    let mut user_2 = Message::new("user-2", Role::User, "Summarize what you found.");
    user_2.created_at = chrono::DateTime::parse_from_rfc3339("2026-03-15T10:35:00Z")
        .expect("valid timestamp")
        .with_timezone(&chrono::Utc);
    let turn_2_call_1 = build_chat_request(
        vec![sys, user_1, asst_1, tool_1, user_2],
        &session_ctx,
        &config,
        &guard,
        &exec_ctx,
    );

    assert!(turn_1_call_2.messages[1].content.starts_with("[sent "));
    assert_eq!(
        turn_1_call_2.messages[1].content,
        turn_2_call_1.messages[1].content
    );
    assert_eq!(turn_1_call_2.messages[2].id, turn_2_call_1.messages[2].id);
    assert_eq!(
        turn_1_call_2.messages[3].content,
        turn_2_call_1.messages[3].content
    );
    assert!(turn_2_call_1.messages[4].content.starts_with("[sent "));
    assert!(turn_2_call_1.messages[4]
        .content
        .ends_with("Summarize what you found."));
}
