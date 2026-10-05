use rushdino_common::models::{Message, ToolCall};
use rushdino_providers::types::Usage;

use rushdino_providers::estimate_tokens;

pub(crate) fn accumulate_usage(total: &mut Option<Usage>, usage: &Usage) {
    let context_tokens = Some(usage.prompt_tokens.saturating_add(usage.completion_tokens));
    match total {
        Some(current) => {
            current.prompt_tokens = current.prompt_tokens.saturating_add(usage.prompt_tokens);
            current.completion_tokens = current
                .completion_tokens
                .saturating_add(usage.completion_tokens);
            current.total_tokens = current.total_tokens.saturating_add(usage.total_tokens);
            current.cache_read_tokens =
                add_reported(current.cache_read_tokens, usage.cache_read_tokens);
            current.cache_write_tokens =
                add_reported(current.cache_write_tokens, usage.cache_write_tokens);
            current.context_tokens = context_tokens;
        }
        None => {
            *total = Some(Usage {
                context_tokens,
                ..usage.clone()
            });
        }
    }
}

fn add_reported(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    match (a, b) {
        (None, None) => None,
        _ => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
    }
}

pub(crate) fn estimate_turn_usage(
    messages: &[Message],
    content: &str,
    tool_calls: &[ToolCall],
) -> Usage {
    let prompt_tokens = messages
        .iter()
        .map(|message| estimate_tokens(&message.content) as u32)
        .sum::<u32>();
    let tool_call_tokens = tool_calls
        .iter()
        .map(estimate_tool_call_tokens)
        .sum::<u32>();
    let completion_tokens = (estimate_tokens(content) as u32).saturating_add(tool_call_tokens);

    Usage {
        prompt_tokens,
        completion_tokens,
        total_tokens: prompt_tokens.saturating_add(completion_tokens),
        ..Usage::default()
    }
}

fn estimate_tool_call_tokens(call: &ToolCall) -> u32 {
    let arguments = serde_json::to_string(&call.arguments).unwrap_or_default();
    let rendered = format!("{} {}", call.name, arguments);
    estimate_tokens(&rendered) as u32
}

#[cfg(test)]
#[path = "usage_accounting_tests.rs"]
mod tests;
