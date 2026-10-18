use rushdino_common::models::{Message, Role};
use rushdino_providers::estimate_tokens;

pub(crate) fn completed_tool_history(messages: &[Message]) -> Vec<Message> {
    let results: std::collections::HashMap<&str, &Message> = messages
        .iter()
        .filter(|message| message.role == Role::Tool)
        .map(|message| (message.id.as_str(), message))
        .collect();
    let mut context = Vec::with_capacity(messages.len());
    for message in messages {
        if message.role == Role::Tool {
            continue;
        }
        if let Some(calls) = message
            .tool_calls
            .as_ref()
            .filter(|calls| message.role == Role::Assistant && !calls.is_empty())
        {
            let tools: Option<Vec<&Message>> = calls
                .iter()
                .map(|call| results.get(call.id.as_str()).copied())
                .collect();
            if let Some(tools) = tools {
                context.push(message.clone());
                context.extend(tools.into_iter().cloned());
            }
        } else {
            context.push(message.clone());
        }
    }
    context
}

/// Group messages into atomic blocks that must be kept or dropped together.
///
/// An assistant message that contains `tool_calls` is grouped with all
/// immediately following `Tool` messages. Dropping only one side would
/// produce an invalid conversation for OpenAI-compatible providers.
fn build_groups(messages: &[Message]) -> Vec<Vec<&Message>> {
    let mut groups: Vec<Vec<&Message>> = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        let msg = &messages[i];
        if msg.role == Role::Assistant && msg.tool_calls.as_ref().is_some_and(|tc| !tc.is_empty()) {
            let mut group = vec![msg];
            i += 1;
            while i < messages.len() && messages[i].role == Role::Tool {
                group.push(&messages[i]);
                i += 1;
            }
            groups.push(group);
        } else {
            groups.push(vec![msg]);
            i += 1;
        }
    }
    groups
}

pub fn truncate_messages(messages: &[Message], max_tokens: usize) -> Vec<Message> {
    if messages.is_empty() {
        return Vec::new();
    }

    let groups = build_groups(messages);

    let mut keep: Vec<Vec<Message>> = Vec::new();
    let mut used = 0_usize;

    // Always keep the first group (system prompt).
    if let Some(first) = groups.first() {
        let cost: usize = first.iter().map(|m| estimate_tokens(&m.content)).sum();
        used += cost;
        keep.push(first.iter().map(|m| (*m).clone()).collect());
    }

    // Always keep the last group (most recent user/assistant message) to ensure
    // providers receive at least one non-system input message.
    if groups.len() > 1 {
        let last = groups.last().unwrap();
        let cost: usize = last.iter().map(|m| estimate_tokens(&m.content)).sum();
        used += cost;
        keep.push(last.iter().map(|m| (*m).clone()).collect());
    }

    // Walk remaining groups from most-recent to oldest, keeping whole groups.
    for group in groups.iter().rev() {
        // Skip the first group (already kept) and last group (already kept).
        if std::ptr::eq(group.as_ptr(), groups[0].as_ptr()) {
            continue;
        }
        if std::ptr::eq(group.as_ptr(), groups.last().unwrap().as_ptr()) {
            continue;
        }
        let cost: usize = group.iter().map(|m| estimate_tokens(&m.content)).sum();
        if used + cost > max_tokens {
            break;
        }
        used += cost;
        keep.push(group.iter().map(|m| (*m).clone()).collect());
    }

    keep.reverse();
    keep.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use rushdino_common::models::{Message, Role, ToolCall};

    use super::truncate_messages;

    fn msg(id: &str, role: Role, content: &str) -> Message {
        Message::new(id, role, content)
    }

    fn assistant_with_tool_calls(id: &str, content: &str) -> Message {
        Message {
            tool_calls: Some(vec![ToolCall {
                id: format!("call_{id}"),
                name: "test_tool".to_owned(),
                arguments: serde_json::json!({}),
            }]),
            ..Message::new(id, Role::Assistant, content)
        }
    }

    #[test]
    fn truncate_messages_keeps_or_drops_a_tool_group_as_a_unit() {
        let cases = [
            (
                "budget fits the tool group",
                vec![
                    msg("1", Role::System, "sys"),
                    msg("2", Role::User, "hello"),
                    assistant_with_tool_calls("3", "thinking"),
                    msg("call_3", Role::Tool, "tool result"),
                    msg("5", Role::User, "latest"),
                ],
                1000,
                ("3", "call_3"),
                vec!["3", "call_3"],
            ),
            (
                // The tool group + user message exceed the budget, so the tool
                // group is dropped entirely, never leaving orphan tool results.
                "budget too small for the tool group",
                vec![
                    msg("1", Role::System, "sys"),
                    assistant_with_tool_calls("2", &"x".repeat(400)),
                    msg("call_2", Role::Tool, &"y".repeat(400)),
                    msg("4", Role::User, "latest"),
                ],
                30,
                ("2", "call_2"),
                vec!["1", "4"],
            ),
        ];
        for (label, messages, budget, (assistant, tool), kept) in cases {
            let out = truncate_messages(&messages, budget);
            let has = |id: &str| out.iter().any(|m| m.id == id);
            assert_eq!(
                has(assistant),
                has(tool),
                "{label}: tool group must be atomic"
            );
            for id in kept {
                assert!(has(id), "{label}: keeps {id}");
            }
        }
    }
}
