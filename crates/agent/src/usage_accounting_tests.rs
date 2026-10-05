use chrono::Utc;
use serde_json::json;

use rushdino_common::models::{Message, Role, ToolCall};
use rushdino_providers::types::Usage;

use super::{accumulate_usage, estimate_turn_usage};

#[test]
fn context_token_estimate_is_sum_of_message_char_counts_divided_by_4() {
    use rushdino_providers::estimate_tokens;

    let messages = [
        Message {
            id: "1".to_owned(),
            role: Role::System,
            content: "a".repeat(400), // 400 chars → 100 tokens
            tool_calls: None,
            rich_content: None,
            thinking: None,
            trace_id: None,
            cache_breakpoint: None,
            is_ephemeral: None,
            system_layers: None,
            created_at: Utc::now(),
        },
        Message {
            id: "2".to_owned(),
            role: Role::User,
            content: "b".repeat(200), // 200 chars → 50 tokens
            tool_calls: None,
            rich_content: None,
            thinking: None,
            trace_id: None,
            cache_breakpoint: None,
            is_ephemeral: None,
            system_layers: None,
            created_at: Utc::now(),
        },
    ];

    let token_estimate: usize = messages.iter().map(|m| estimate_tokens(&m.content)).sum();
    assert_eq!(token_estimate, 150);
}

#[test]
fn accumulates_usage_across_iterations() {
    let mut total = None;
    accumulate_usage(
        &mut total,
        &Usage {
            prompt_tokens: 10,
            completion_tokens: 5,
            total_tokens: 15,
            ..Usage::default()
        },
    );
    accumulate_usage(
        &mut total,
        &Usage {
            prompt_tokens: 20,
            completion_tokens: 8,
            total_tokens: 28,
            ..Usage::default()
        },
    );

    let total = total.expect("usage should be accumulated");
    assert_eq!(total.prompt_tokens, 30);
    assert_eq!(total.completion_tokens, 13);
    assert_eq!(total.total_tokens, 43);
}

#[test]
fn estimates_turn_usage_from_messages_and_tool_calls() {
    let messages = vec![
        Message {
            id: "1".to_owned(),
            role: Role::System,
            content: "system prompt".to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            trace_id: None,
            cache_breakpoint: None,
            is_ephemeral: None,
            system_layers: None,
            created_at: Utc::now(),
        },
        Message {
            id: "2".to_owned(),
            role: Role::User,
            content: "user prompt".to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            trace_id: None,
            cache_breakpoint: None,
            is_ephemeral: None,
            system_layers: None,
            created_at: Utc::now(),
        },
    ];
    let tool_calls = vec![ToolCall {
        id: "call-1".to_owned(),
        name: "search".to_owned(),
        arguments: json!({ "q": "metrics" }),
    }];

    let usage = estimate_turn_usage(&messages, "assistant output", &tool_calls);
    assert!(usage.prompt_tokens > 0);
    assert!(usage.completion_tokens > 0);
    assert_eq!(
        usage.total_tokens,
        usage.prompt_tokens + usage.completion_tokens
    );
}
