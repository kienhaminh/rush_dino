use super::*;

fn record(tool: &str, is_error: bool) -> ToolTimingRecord {
    ToolTimingRecord {
        tool_call_id: format!("call-{tool}"),
        tool_name: tool.to_owned(),
        arguments: serde_json::json!({}),
        result: String::new(),
        is_error,
        duration_ms: 0,
        span_id: None,
    }
}

#[test]
fn wrap_up_notice_says_no_file_change_when_only_reads_or_failed_edits_ran() {
    let notice = wrap_up_notice(true, &[record("read", false), record("edit", true)]);

    assert!(notice.content.contains("A repeated tool call was refused"));
    assert!(notice
        .content
        .contains("No `write` or `edit` call succeeded this turn."));
    assert_eq!(notice.is_ephemeral, Some(true));
}

#[test]
fn wrap_up_notice_counts_successful_writes_and_edits() {
    let notice = wrap_up_notice(
        false,
        &[
            record("write", false),
            record("edit", false),
            record("edit", false),
        ],
    );

    assert!(notice.content.contains("tool-call limit"));
    assert!(notice
        .content
        .contains("`write` succeeded 1 time this turn. `edit` succeeded 2 times this turn."));
    assert!(!notice.content.contains("No `write`"));
}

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
fn build_chat_request_preserves_identical_turn_clock_message_across_iterations() {
    let session_ctx = SessionToolContext::new(Vec::new());
    let config = AgentConfig::default();
    let guard = TurnGuard::new(3);

    let mut user_msg = Message::new("user-1", Role::User, "Inspect the workspace.");
    user_msg.created_at = chrono::DateTime::parse_from_rfc3339("2026-03-15T10:30:45Z")
        .expect("valid timestamp")
        .with_timezone(&chrono::Utc);
    let base_messages = vec![Message::new("sys", Role::System, "system prompt"), user_msg];
    let turn_time = crate::runtime_context::current_time_message_for(&base_messages);
    assert!(
        turn_time.content.contains("UTC time: 2026-03-15T10:30:45Z"),
        "turn clock must use the user message's created_at timestamp: {}",
        turn_time.content
    );

    let req_iter_0 = build_chat_request(
        base_messages.clone(),
        &session_ctx,
        &config,
        &guard,
        &turn_time,
    );

    let mut iter_1_messages = base_messages;
    iter_1_messages.push(Message::new("asst-1", Role::Assistant, "calling tool"));
    iter_1_messages.push(Message::new("tool-1", Role::Tool, "result"));
    let req_iter_1 = build_chat_request(iter_1_messages, &session_ctx, &config, &guard, &turn_time);

    // Both iterations share the exact same ephemeral clock message ID and content before User("user-1"),
    // keeping the prompt cache prefix stable within the turn.
    assert_eq!(req_iter_0.messages[1].id, req_iter_1.messages[1].id);
    assert_eq!(
        req_iter_0.messages[1].content,
        req_iter_1.messages[1].content
    );
    assert_eq!(req_iter_0.messages[2].id, "user-1");
    assert_eq!(req_iter_1.messages[2].id, "user-1");
}
