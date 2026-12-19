use rushdino_common::models::{Message, Role};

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
