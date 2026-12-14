//! Conversation history compaction.
//!
//! When the running `messages` vector approaches `max_context_tokens`, `compact_messages`
//! replaces the oldest groups with a single LLM-generated summary exchange, preserving
//! key facts without consuming the full token budget.

use uuid::Uuid;

use rushdino_common::{
    config::CompactionConfig,
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel},
    Provider,
};

use rushdino_providers::estimate_tokens;

/// How long the summary call may take before the turn continues uncompacted.
const SUMMARY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Maximum output tokens for the compaction LLM call.
const SUMMARY_MAX_TOKENS: u32 = 2048;

const SNIPPET_MAX_BYTES: usize = 4_000;
const SNIPPET_HEAD_BYTES: usize = 2_500;
const SNIPPET_TAIL_BYTES: usize = 1_500;

/// Estimates tokens for a message, including both `content` and any serialized `tool_calls`.
pub(crate) fn estimate_message_tokens(message: &Message) -> usize {
    let content_tokens = estimate_tokens(&message.content);
    let tool_tokens = message
        .tool_calls
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|call| {
            let args = serde_json::to_string(&call.arguments).unwrap_or_default();
            estimate_tokens(&call.name) + estimate_tokens(&args)
        })
        .sum::<usize>();
    // Conservative patch budget for transient images; the provider reports
    // actual usage separately.
    let image_tokens = message.tool_image.as_ref().map_or(0, |image| {
        image.width.div_ceil(32) as usize * image.height.div_ceil(32) as usize * 2
    });
    content_tokens + tool_tokens + image_tokens
}

/// Estimates tokens across active tool schemas presented to the model.
pub fn estimate_tool_definitions_tokens(
    tools: &[rushdino_providers::types::ToolDefinition],
) -> usize {
    tools
        .iter()
        .map(|tool| {
            let params = serde_json::to_string(&tool.parameters).unwrap_or_default();
            estimate_tokens(&tool.name)
                + estimate_tokens(&tool.description)
                + estimate_tokens(&params)
        })
        .sum()
}

/// Returns `true` when estimated message and active tool-schema tokens exceed the threshold.
pub fn needs_compaction_with_tools(
    messages: &[Message],
    tools: &[rushdino_providers::types::ToolDefinition],
    max_tokens: usize,
    ratios: &CompactionConfig,
) -> bool {
    let total: usize = messages.iter().map(estimate_message_tokens).sum::<usize>()
        + estimate_tool_definitions_tokens(tools);
    (total as f64) > (max_tokens as f64 * ratios.threshold)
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
/// - The system prompt and leading ephemeral context are kept verbatim.
/// - The most-recent groups that fit within `keep_recent * max_tokens` are kept verbatim,
///   and always the latest group.
/// - Groups in between are summarised into a synthetic `[User] Compacted history` /
///   `[Assistant] Understood` exchange.
/// - Returns `messages` unchanged if there is nothing to compact or the LLM call fails;
///   the flag is true only when the summary call failed or timed out.
pub async fn compact_messages(
    provider: &Provider,
    messages: Vec<Message>,
    max_tokens: usize,
    ratios: &CompactionConfig,
) -> (Vec<Message>, bool) {
    match compact_messages_inner(
        provider,
        &messages,
        max_tokens,
        ratios,
        KeepPolicy::Automatic,
    )
    .await
    {
        Ok((messages, _changed)) => (messages, false),
        Err(error) => {
            tracing::warn!(error = %error, "compaction failed — keeping original messages");
            (messages, true)
        }
    }
}

/// Compact older exchanges on operator request, even while automatic compaction would wait.
/// Keeps the latest exchange and the configured `keep_recent` share of the current history.
/// Returns the original messages with `changed = false` when no prior exchange can be folded.
pub async fn compact_messages_manually(
    provider: &Provider,
    messages: &[Message],
    max_tokens: usize,
    ratios: &CompactionConfig,
) -> Result<(Vec<Message>, bool)> {
    compact_messages_inner(provider, messages, max_tokens, ratios, KeepPolicy::Manual).await
}

/// Whether a manual request has older history available to summarize.
pub fn needs_manual_compaction(
    messages: &[Message],
    max_tokens: usize,
    ratios: &CompactionConfig,
) -> bool {
    compaction_window(messages, max_tokens, ratios, KeepPolicy::Manual).is_some()
}

#[derive(Clone, Copy)]
enum KeepPolicy {
    Automatic,
    Manual,
}

async fn compact_messages_inner(
    provider: &Provider,
    messages: &[Message],
    max_tokens: usize,
    ratios: &CompactionConfig,
    policy: KeepPolicy,
) -> Result<(Vec<Message>, bool)> {
    let Some((prefix_end, compact_start, keep_start, keep_count)) =
        compaction_window(messages, max_tokens, ratios, policy)
    else {
        return Ok((messages.to_vec(), false));
    };
    let to_compact = &messages[compact_start..keep_start];

    let summary = tokio::time::timeout(SUMMARY_TIMEOUT, summarize_history(provider, to_compact))
        .await
        .map_err(|_| AppError::Provider("Conversation compaction timed out.".to_owned()))??;
    if summary.trim().is_empty() {
        return Err(AppError::Provider(
            "The compaction provider returned an empty summary.".to_owned(),
        ));
    }

    tracing::info!(
        compacted = to_compact.len(),
        kept_recent = keep_count,
        "conversation history compacted"
    );

    let mut result = messages[..prefix_end].to_vec();
    result.extend(summary_pair(&summary));
    result.extend_from_slice(&messages[keep_start..]);
    Ok((result, true))
}

fn compaction_window(
    messages: &[Message],
    max_tokens: usize,
    ratios: &CompactionConfig,
    policy: KeepPolicy,
) -> Option<(usize, usize, usize, usize)> {
    let groups = group_indices(messages);
    let prefix_groups = groups
        .iter()
        .take_while(|(start, _)| *start == 0 || messages[*start].is_ephemeral == Some(true))
        .count();

    let minimum_keep = match policy {
        KeepPolicy::Automatic => 1,
        KeepPolicy::Manual => latest_exchange_group_count(messages, &groups, prefix_groups),
    };
    if groups.len() <= prefix_groups + minimum_keep {
        return None;
    }

    let configured_budget = (max_tokens as f64 * ratios.keep_recent) as usize;
    let keep_budget = match policy {
        KeepPolicy::Automatic => configured_budget,
        KeepPolicy::Manual => {
            let transcript_tokens: usize = messages.iter().map(estimate_message_tokens).sum();
            (transcript_tokens.min(max_tokens) as f64 * ratios.keep_recent.clamp(0.0, 0.95))
                as usize
        }
    };
    let mut used = 0usize;
    let mut keep_count = 0usize;

    for &(start, end) in groups[prefix_groups..].iter().rev() {
        let cost: usize = messages[start..end]
            .iter()
            .map(estimate_message_tokens)
            .sum();
        if keep_count >= minimum_keep && used + cost > keep_budget {
            break;
        }
        used += cost;
        keep_count += 1;
    }

    let mut compact_end_group = groups.len().saturating_sub(keep_count);
    if matches!(policy, KeepPolicy::Manual) {
        while compact_end_group > prefix_groups {
            let (start, _) = groups[compact_end_group];
            if messages[start].role == Role::User && summary_of(&messages[start]).is_none() {
                break;
            }
            compact_end_group -= 1;
        }
    }
    if compact_end_group <= prefix_groups {
        return None; // Everything fits in the keep budget
    }

    let prefix_end = groups[prefix_groups - 1].1;
    let compact_start = groups[prefix_groups].0;
    let keep_start = groups[compact_end_group].0;
    (compact_start < keep_start).then_some((prefix_end, compact_start, keep_start, keep_count))
}

fn latest_exchange_group_count(
    messages: &[Message],
    groups: &[(usize, usize)],
    prefix_groups: usize,
) -> usize {
    groups[prefix_groups..]
        .iter()
        .enumerate()
        .rev()
        .find_map(|(offset, (start, end))| {
            messages[*start..*end]
                .iter()
                .any(|message| {
                    message.role == Role::User
                        && message.is_ephemeral != Some(true)
                        && summary_of(message).is_none()
                })
                .then_some(groups.len() - (prefix_groups + offset))
        })
        .unwrap_or(1)
}

const SUMMARY_PREFIX: &str = "[Conversation history — compacted]\n\n";

/// The exchange that stands in for compacted history.
pub fn summary_pair(summary: &str) -> [Message; 2] {
    summary_pair_at(summary, None)
}

/// The exchange that stands in for compacted history, anchored to a persisted timestamp so
/// cross-turn prompt prefixes remain byte-identical across turns.
pub fn summary_pair_at(
    summary: &str,
    compacted_at: Option<chrono::DateTime<chrono::Utc>>,
) -> [Message; 2] {
    let mut user = Message::new(
        Uuid::new_v4().to_string(),
        Role::User,
        format!("{SUMMARY_PREFIX}{summary}"),
    );
    let mut assistant = Message::new(
        Uuid::new_v4().to_string(),
        Role::Assistant,
        "Understood, I have the context from the earlier part of this conversation.".to_owned(),
    );
    if let Some(ts) = compacted_at {
        user.created_at = ts;
        assistant.created_at = ts;
    }
    [user, assistant]
}

/// The summary text when `message` opens a compacted exchange.
pub fn summary_of(message: &Message) -> Option<&str> {
    if message.role != Role::User {
        return None;
    }
    message.content.strip_prefix(SUMMARY_PREFIX)
}

fn format_history_entry(msg: &Message) -> Option<String> {
    // Excerpts and chat memory are rebuilt from their source records. Summarizing them here would duplicate them.
    if msg.is_ephemeral == Some(true)
        && matches!(
            msg.id.as_str(),
            crate::operator_chat::EXCERPTS_ID
                | crate::channel_discussion::EXCERPTS_ID
                | crate::channel_memory::MEMORY_ID
        )
    {
        return None;
    }
    let label = match msg.role {
        Role::System => return None,
        Role::User => "User".to_owned(),
        Role::Assistant => {
            let tools = msg
                .tool_calls
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|call| call.name.as_str())
                .collect::<Vec<_>>();
            if tools.is_empty() {
                "Assistant".to_owned()
            } else {
                format!("Assistant (tools: {})", tools.join(", "))
            }
        }
        Role::Tool => "Tool result".to_owned(),
    };
    let snippet = if msg.content.len() > SNIPPET_MAX_BYTES {
        let head_end = msg.content.floor_char_boundary(SNIPPET_HEAD_BYTES);
        let tail_start = msg
            .content
            .ceil_char_boundary(msg.content.len().saturating_sub(SNIPPET_TAIL_BYTES));
        format!(
            "{}…(truncated)…{}",
            &msg.content[..head_end],
            &msg.content[tail_start..]
        )
    } else {
        msg.content.clone()
    };
    Some(format!("[{label}]: {snippet}\n\n"))
}

async fn summarize_history(provider: &Provider, messages: &[Message]) -> Result<String> {
    let mut history = String::new();
    for msg in messages {
        if let Some(entry) = format_history_entry(msg) {
            history.push_str(&entry);
        }
    }

    let prompt = format!(
        "Summarize the following conversation history into a contract-preserving context note.\n\
         Use these exact headings and concise bullet points. Preserve exact identifiers (file paths, \
         run/agent IDs, URLs, error codes) and never promote unverified claims or pending runs to completed.\n\n\
         ### 1. User Goal & Active Constraints / Anti-Jobs\n\
         - Original operator goal, scope boundaries, explicit exclusions, and anti-jobs still in force.\n\
         ### 2. Verified Facts & Proof\n\
         - Only facts directly observed in tool outputs, files, or verified proofs (include paths/IDs).\n\
         ### 3. Pending / Unverified Work\n\
         - Admitted runs, delegated tasks, or open questions without verified completion.\n\
         ### 4. Approvals & Decisions\n\
         - Operator approvals or refusals and their exact target scope (reference only, not blanket authority).\n\
         ### 5. Active Files, Artifacts & Processes\n\
         - Modified/created files, produced artifacts, and running background processes.\n\
         ### 6. Next Concrete Step\n\
         - The immediate remaining action or decision needed.\n\n\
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
            mcp_bridge: None,
            cli_sandbox: Default::default(),
        },
        crate::tracing::Purpose::Compaction,
        None,
    )
    .await?;

    Ok(response.content)
}

#[cfg(test)]
#[path = "compaction_tests.rs"]
mod tests;
