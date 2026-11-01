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
