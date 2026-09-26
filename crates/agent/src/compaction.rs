//! Conversation history compaction.
//!
//! When the running `messages` vector approaches `max_context_tokens`, `compact_messages`
//! replaces the oldest groups with a single LLM-generated summary exchange, preserving
//! key facts without consuming the full token budget.

use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role},
    Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel},
    Provider,
};

use crate::context::estimate_tokens;

/// Trigger compaction when total estimated tokens exceed this fraction of `max_tokens`.
pub const COMPACT_THRESHOLD: f64 = 0.75;
/// Keep the most-recent groups that together fit within this fraction of `max_tokens` verbatim.
pub const KEEP_RECENT_BUDGET: f64 = 0.40;
/// Maximum output tokens for the compaction LLM call.
const SUMMARY_MAX_TOKENS: u32 = 2048;

tokio::task_local! {
    static RATIOS: (f64, f64);
}

/// Runs `future` with a Variant's threshold and keep-recent fractions.
pub async fn with_ratios<F: std::future::Future>(
    threshold: f64,
    keep_recent: f64,
    future: F,
) -> F::Output {
    RATIOS.scope((threshold, keep_recent), future).await
}

fn ratios() -> (f64, f64) {
    RATIOS
        .try_with(|ratios| *ratios)
        .unwrap_or((COMPACT_THRESHOLD, KEEP_RECENT_BUDGET))
}

/// Returns `true` when total estimated tokens exceed the threshold fraction of `max_tokens`.
pub fn needs_compaction(messages: &[Message], max_tokens: usize) -> bool {
    let total: usize = messages.iter().map(|m| estimate_tokens(&m.content)).sum();
    (total as f64) > (max_tokens as f64 * ratios().0)
}

/// Returns (start_inclusive, end_exclusive) index pairs for each atomic group.
/// An assistant message with tool_calls is grouped with all following Tool messages.
fn group_indices(messages: &[Message]) -> Vec<(usize, usize)> {
    let mut groups = Vec::new();
    let mut i = 0;
    while i < messages.len() {
        if messages[i].role == Role::Assistant
            && messages[i]
                .tool_calls
                .as_ref()
                .is_some_and(|tc| !tc.is_empty())
        {
            let start = i;
            i += 1;
            while i < messages.len() && messages[i].role == Role::Tool {
                i += 1;
            }
            groups.push((start, i));
        } else {
            groups.push((i, i + 1));
            i += 1;
        }
    }
    groups
}

/// Compact the oldest message groups into a summary exchange.
///
/// - The system prompt group (index 0) is always kept verbatim.
/// - The most-recent groups that fit within `KEEP_RECENT_BUDGET * max_tokens` are kept verbatim,
///   and always the latest group.
/// - Groups in between are summarised into a synthetic `[User] Compacted history` /
///   `[Assistant] Understood` exchange.
/// - Returns `messages` unchanged if there is nothing to compact or the LLM call fails.
pub async fn compact_messages(
    provider: &Provider,
    messages: Vec<Message>,
    max_tokens: usize,
) -> Vec<Message> {
    let groups = group_indices(&messages);

    if groups.len() <= 2 {
        return messages; // system + at most one other group — nothing to compact
    }

    let keep_budget = (max_tokens as f64 * ratios().1) as usize;
    let mut used = 0usize;
    let mut keep_count = 0usize;

    for &(start, end) in groups[1..].iter().rev() {
        let cost: usize = messages[start..end]
            .iter()
            .map(|m| estimate_tokens(&m.content))
            .sum();
        if keep_count > 0 && used + cost > keep_budget {
            break;
        }
        used += cost;
        keep_count += 1;
    }

    let compact_end_group = groups.len().saturating_sub(keep_count);
    if compact_end_group <= 1 {
        return messages; // Everything fits in the keep budget
    }

    let sys_end = groups[0].1;
    let compact_start = groups[1].0;
    let keep_start = groups[compact_end_group].0;

    let to_compact = &messages[compact_start..keep_start];
    if to_compact.is_empty() {
        return messages;
    }

    let summary = match summarize_history(provider, to_compact).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "compaction LLM call failed — keeping original messages");
            return messages;
        }
    };

    tracing::info!(
        compacted = to_compact.len(),
        kept_recent = keep_count,
        "conversation history compacted"
    );

    let mut result = messages[..sys_end].to_vec();
    result.extend(summary_pair(&summary));
    result.extend_from_slice(&messages[keep_start..]);
    result
}

const SUMMARY_PREFIX: &str = "[Conversation history — compacted]\n\n";

/// The exchange that stands in for compacted history.
pub fn summary_pair(summary: &str) -> [Message; 2] {
    [
        Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            format!("{SUMMARY_PREFIX}{summary}"),
        ),
        Message::new(
            Uuid::new_v4().to_string(),
            Role::Assistant,
            "Understood, I have the context from the earlier part of this conversation.".to_owned(),
        ),
    ]
}

/// The summary text when `message` opens a compacted exchange.
pub fn summary_of(message: &Message) -> Option<&str> {
    if message.role != Role::User {
        return None;
    }
    message.content.strip_prefix(SUMMARY_PREFIX)
}

/// Truncate `s` to at most `max_bytes` bytes, ensuring the result ends on a
/// valid UTF-8 character boundary. Never panics on multi-byte characters.
fn safe_truncate(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    // Walk backward from max_bytes to find the last valid char boundary.
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

async fn summarize_history(provider: &Provider, messages: &[Message]) -> Result<String> {
    let mut history = String::new();
    for msg in messages {
        let label = match msg.role {
            Role::System => continue,
            Role::User => "User",
            Role::Assistant => "Assistant",
            Role::Tool => "Tool result",
        };
        let snippet = if msg.content.len() > 2_000 {
            format!("{}…(truncated)", safe_truncate(&msg.content, 2_000))
        } else {
            msg.content.clone()
        };
        history.push_str(&format!("[{label}]: {snippet}\n\n"));
    }

    let prompt = format!(
        "Summarize the following conversation history into a compact context note.\n\
         Focus on:\n\
         - What the user asked or requested\n\
         - What tools were called and the key information found\n\
         - Important facts, decisions, or discoveries\n\
         - What has been completed and what remains pending\n\n\
         Be concise. Use bullet points. Preserve specific details that may be needed \
         later (file names, URLs, key facts, exact values).\n\n\
         Conversation history:\n{history}"
    );

    let response = crate::tracing::traced::chat(
        provider,
        ChatRequest {
            messages: vec![Message::new(Uuid::new_v4().to_string(), Role::User, prompt)],
            tools: None,
            temperature: Some(0.1),
            max_tokens: Some(SUMMARY_MAX_TOKENS),
            model: None,
            thinking_level: Some(ThinkingLevel::Off),
            prompt_cache_key: None,
            system_layers: None,
        },
        crate::tracing::Purpose::Compaction,
        None,
    )
    .await?;

    Ok(response.content)
}

#[cfg(test)]
mod tests {
    use rushdino_common::models::{Message, Role};

    use super::{group_indices, needs_compaction, safe_truncate};

    fn msg(role: Role, content: &str) -> Message {
        Message::new(uuid::Uuid::new_v4().to_string(), role, content)
    }

    #[test]
    fn no_compaction_when_under_threshold() {
        let messages: Vec<_> = (0..10).map(|_| msg(Role::User, &"a".repeat(100))).collect();
        // 10 * (100/4) = 250 tokens, threshold 75% of 1000 = 750 — not reached
        assert!(!needs_compaction(&messages, 1000));
    }

    #[test]
    fn compaction_needed_when_over_threshold() {
        let messages: Vec<_> = (0..10).map(|_| msg(Role::User, &"a".repeat(400))).collect();
        // 10 * 100 = 1000 tokens, threshold 75% of 1000 = 750 — exceeded
        assert!(needs_compaction(&messages, 1000));
    }

    #[test]
    fn group_indices_singleton_for_plain_messages() {
        let messages = vec![
            msg(Role::System, "sys"),
            msg(Role::User, "hello"),
            msg(Role::Assistant, "hi"),
        ];
        let groups = group_indices(&messages);
        assert_eq!(groups, vec![(0, 1), (1, 2), (2, 3)]);
    }

    #[test]
    fn group_indices_bundles_tool_calls_with_results() {
        use rushdino_common::models::ToolCall;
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
    fn safe_truncate_multibyte_does_not_panic() {
        // Each CJK char is 3 bytes. "你好" repeated 400 times = 2400 bytes.
        let long_cjk = "你好".repeat(400);
        assert!(long_cjk.len() > 2_000);
        // Must not panic:
        let result = safe_truncate(&long_cjk, 2_000);
        // Must be valid UTF-8 (no partial char):
        assert!(std::str::from_utf8(result.as_bytes()).is_ok());
        assert!(result.len() <= 2_000);
    }

    #[test]
    fn safe_truncate_ascii_within_limit_unchanged() {
        let s = "hello world";
        assert_eq!(safe_truncate(s, 2_000), s);
    }

    #[test]
    fn safe_truncate_ascii_over_limit_cut_at_boundary() {
        let s = "a".repeat(3_000);
        let result = safe_truncate(&s, 2_000);
        assert_eq!(result.len(), 2_000);
    }
}
