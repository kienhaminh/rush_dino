use rushdino_common::{
    config::CompactionConfig,
    models::{Message, Role, ToolCall},
};

use super::{
    compaction_window, format_history_entry, group_indices, needs_compaction_with_tools, KeepPolicy,
};

fn msg(role: Role, content: &str) -> Message {
    Message::new(uuid::Uuid::new_v4().to_string(), role, content)
}

#[test]
fn group_indices_bundles_tool_calls_with_results() {
    let mut assistant_msg = msg(Role::Assistant, "thinking");
    assistant_msg.tool_calls = Some(vec![ToolCall {
        id: "c1".to_owned(),
        name: "read".to_owned(),
        arguments: serde_json::json!({}),
    }]);
    let messages = vec![
        msg(Role::System, "sys"),
        msg(Role::User, "hello"),
        assistant_msg,
        msg(Role::Tool, "file content"),
        msg(Role::User, "thanks"),
    ];
    let groups = group_indices(&messages);
    // System, User, [Assistant+Tool], User
    assert_eq!(groups, vec![(0, 1), (1, 2), (2, 4), (4, 5)]);
}

#[test]
fn needs_compaction_counts_tool_call_arguments_in_token_budget() {
    let ratios = CompactionConfig {
        threshold: 0.75,
        keep_recent: 0.25,
    };
    let mut assistant_write = msg(Role::Assistant, "");
    assistant_write.tool_calls = Some(vec![ToolCall {
        id: "call-write".to_owned(),
        name: "write".to_owned(),
        arguments: serde_json::json!({
            "path": "src/lib.rs",
            "content": "x".repeat(4_000),
        }),
    }]);
    let messages = vec![
        msg(Role::System, "sys"),
        msg(Role::User, "write file"),
        assistant_write,
        msg(Role::Tool, "ok"),
    ];
    assert!(
        needs_compaction_with_tools(&messages, &[], 1_000, &ratios),
        "large tool_calls arguments should count toward the compaction threshold"
    );
}

#[test]
fn compaction_window_counts_tool_call_arguments_when_sizing_recent_groups() {
    let ratios = CompactionConfig {
        threshold: 0.75,
        keep_recent: 0.20,
    };
    let mut big_tool_msg = msg(Role::Assistant, "");
    big_tool_msg.tool_calls = Some(vec![ToolCall {
        id: "call-edit".to_owned(),
        name: "edit".to_owned(),
        arguments: serde_json::json!({
            "path": "src/main.rs",
            "oldText": "a".repeat(2_000),
            "newText": "b".repeat(2_000),
        }),
    }]);
    let messages = vec![
        msg(Role::System, "sys"),
        msg(Role::User, "turn 1"),
        msg(Role::Assistant, "reply 1"),
        big_tool_msg,
        msg(Role::Tool, "applied"),
        msg(Role::User, "turn 2"),
    ];
    let window = compaction_window(&messages, 1_000, &ratios, KeepPolicy::Automatic)
        .expect("should compact older groups when tool call arguments exceed keep_recent budget");
    let (_prefix_end, compact_start, keep_start, keep_count) = window;
    assert_eq!(compact_start, 1);
    assert_eq!(keep_start, 5);
    assert_eq!(keep_count, 1);
}

#[test]
fn compaction_keeps_pending_tool_audio_even_before_a_steering_message() {
    let mut assistant = msg(Role::Assistant, "");
    assistant.tool_calls = Some(vec![ToolCall {
        id: "clip".into(),
        name: "video".into(),
        arguments: serde_json::json!({"action": "listen_audio"}),
    }]);
    let mut clip = Message::new("clip", Role::Tool, "metadata");
    clip.attachments
        .push(rushdino_common::models::UserAttachment::Audio {
            filename: "clip.mp3".into(),
            format: "mp3",
            mime_type: "audio/mpeg",
            data: std::sync::Arc::from([42]),
        });
    let messages = vec![
        msg(Role::System, "sys"),
        msg(Role::User, "old request"),
        assistant,
        clip,
        msg(Role::User, "check the ending too"),
    ];
    let (_, _, keep_start, keep_count) = compaction_window(
        &messages,
        100,
        &CompactionConfig::default(),
        KeepPolicy::Automatic,
    )
    .unwrap();
    assert_eq!((keep_start, keep_count), (2, 2));
}

#[test]
fn format_history_entry_preserves_head_and_tail_and_tool_names() {
    let mut assistant = msg(
        Role::Assistant,
        &format!("HEAD_MARKER {} TAIL_MARKER", "x".repeat(5_000)),
    );
    assistant.tool_calls = Some(vec![
        ToolCall {
            id: "1".to_owned(),
            name: "read".to_owned(),
            arguments: serde_json::json!({}),
        },
        ToolCall {
            id: "2".to_owned(),
            name: "edit".to_owned(),
            arguments: serde_json::json!({}),
        },
    ]);

    let formatted = format_history_entry(&assistant).expect("assistant entry is formatted");
    assert!(
        formatted.contains("Assistant (tools: read, edit)"),
        "{formatted}"
    );
    assert!(formatted.contains("HEAD_MARKER"), "{formatted}");
    assert!(formatted.contains("TAIL_MARKER"), "{formatted}");
    assert!(formatted.contains("…(truncated)…"), "{formatted}");
}

#[test]
fn needs_compaction_with_tools_counts_tool_schemas_in_budget() {
    let ratios = CompactionConfig {
        threshold: 0.75,
        keep_recent: 0.25,
    };
    let messages = vec![msg(Role::System, "sys"), msg(Role::User, "hello")];
    assert!(!needs_compaction_with_tools(&messages, &[], 1_000, &ratios));

    let large_tool = rushdino_providers::types::ToolDefinition {
        name: "large_tool".to_owned(),
        description: "d".repeat(3_600),
        parameters: serde_json::json!({ "type": "object", "properties": {} }),
    };
    assert!(needs_compaction_with_tools(
        &messages,
        &[large_tool],
        1_000,
        &ratios
    ));
}

#[test]
fn agent_config_context_window_lookup_drives_budget_and_clamps_to_cap() {
    use rushdino_providers::catalog::{context_budget_with, ContextWindowLookup};

    let cfg = crate::AgentConfig {
        max_context_tokens: 272_000,
        context_window_lookup: Some(ContextWindowLookup::new(|id| match id {
            "openrouter/tiny" => Some(32_000),
            "openrouter/huge" => Some(2_000_000),
            _ => None,
        })),
        ..Default::default()
    };
    assert_eq!(
        context_budget_with(
            "openrouter/tiny",
            cfg.max_context_tokens,
            cfg.context_window_lookup.as_ref(),
        ),
        32_000
    );
    assert_eq!(
        context_budget_with(
            "openrouter/huge",
            cfg.max_context_tokens,
            cfg.context_window_lookup.as_ref(),
        ),
        272_000
    );
}
