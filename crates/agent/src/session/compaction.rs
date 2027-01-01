//! Context compaction: folds older conversation history into a concise summary without
//! splitting tool-call/result rounds.
use crate::provider::{
    CompactRequest, estimate_tokens,
    types::{ChatRequest, ChatResponse, ThinkingLevel, ToolDefinition},
};
use rushdino_common::{
    AppError, Result,
    models::{Message, Role},
};
use uuid::Uuid;

use super::store::CompactionState;
use crate::react_loop::ModelClient;

/// Prompt compiled from `crates/agent/src/prompts/compact.md`.
pub const COMPACT_PROMPT: &str = include_str!("../prompts/compact.md");

/// Thresholds controlling when and how much history gets compacted.
#[derive(Debug, Clone)]
pub struct CompactionConfig {
    /// Trigger compaction only when estimated tokens exceed this threshold.
    pub max_tokens: usize,
    /// Minimum number of trailing messages kept verbatim.
    pub keep_recent: usize,
    /// Optional model override for the summarization call.
    pub model: Option<String>,
    /// Thinking/reasoning effort matching the warm session so providers keep `messages` cached.
    pub thinking_level: ThinkingLevel,
}

impl CompactionConfig {
    /// Clamps a model's reported context window to `MAX_CONTEXT_WINDOW_TOKENS`, falling back to
    /// `DEFAULT_CONTEXT_WINDOW_TOKENS` when unknown or zero.
    pub fn effective_window(reported_window: Option<u32>) -> usize {
        let raw = reported_window
            .map(|w| w as usize)
            .filter(|&w| w > 0)
            .unwrap_or(crate::constants::DEFAULT_CONTEXT_WINDOW_TOKENS);
        raw.min(crate::constants::MAX_CONTEXT_WINDOW_TOKENS)
    }

    /// Computes the compaction trigger threshold (`COMPACTION_TRIGGER_PERCENT`% of effective window).
    pub fn threshold_for_window(reported_window: Option<u32>) -> usize {
        Self::effective_window(reported_window)
            .saturating_mul(crate::constants::COMPACTION_TRIGGER_PERCENT)
            / 100
    }

    /// Returns a [`CompactionConfig`] tuned to `reported_window` (clamped at 500k tokens).
    pub fn for_context_window(reported_window: Option<u32>) -> Self {
        Self {
            max_tokens: Self::threshold_for_window(reported_window),
            ..Self::default()
        }
    }
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            max_tokens: Self::threshold_for_window(None),
            keep_recent: crate::constants::DEFAULT_COMPACTION_KEEP_RECENT,
            model: None,
            thinking_level: ThinkingLevel::default(),
        }
    }
}

/// Output of a successful compaction pass.
#[derive(Debug, Clone)]
pub struct CompactionResult {
    pub state: CompactionState,
    pub remaining: Vec<Message>,
    pub compacted_count: usize,
}

/// Estimates total token count across a slice of request/history messages.
fn estimate_messages_tokens(messages: &[Message]) -> usize {
    let mut total = 0;
    for msg in messages {
        total += estimate_tokens(&msg.content);
        if let Some(calls) = &msg.tool_calls {
            for call in calls {
                total += estimate_tokens(&call.name);
                total += estimate_tokens(&call.arguments.to_string());
            }
        }
    }
    total
}

/// Estimates total token count for an optional prior summary plus active history messages.
pub fn estimate_history_tokens(summary: Option<&str>, history: &[Message]) -> usize {
    summary.map(estimate_tokens).unwrap_or(0) + estimate_messages_tokens(history)
}

/// Finds a safe split index in `history` keeping at least `keep_recent` trailing messages and
/// never separating an assistant `tool_calls` message from its following `Role::Tool` results.
pub fn safe_split_index(history: &[Message], keep_recent: usize) -> usize {
    if history.len() <= keep_recent {
        return 0;
    }
    let mut split = history.len() - keep_recent;
    while split > 0 && history[split].role == Role::Tool {
        split -= 1;
    }
    if split > 0 && history[split - 1].tool_calls.is_some() {
        split -= 1;
    }
    split
}

/// Finds a safe split index for mid-loop overflow compaction: keeps as many recent messages as
/// possible (up to `keep_recent`) while shrinking the retained tail within half of `threshold`.
fn overflow_split_index(history: &[Message], keep_recent: usize, threshold: usize) -> usize {
    if history.is_empty() {
        return 0;
    }
    let tail_budget = threshold / 2;
    for keep in (0..=keep_recent.min(history.len())).rev() {
        let split = if keep == 0 {
            history.len()
        } else {
            safe_split_index(history, keep)
        };
        if split == 0 {
            continue;
        }
        if estimate_messages_tokens(&history[split..]) <= tail_budget {
            return split;
        }
    }
    history.len()
}

/// Compacts `history` when its estimated token count exceeds `config.max_tokens`.
/// Returns `Ok(None)` when below threshold or when no safe prefix can be folded yet.
pub async fn compact_history(
    model: &dyn ModelClient,
    existing_summary: Option<&str>,
    history: &[Message],
    config: &CompactionConfig,
) -> Result<Option<CompactionResult>> {
    if estimate_history_tokens(existing_summary, history) <= config.max_tokens {
        return Ok(None);
    }

    let split = safe_split_index(history, config.keep_recent);
    if split == 0 {
        return Ok(None);
    }

    let transcript = format_transcript(existing_summary, &history[..split]);
    let request = ChatRequest {
        messages: vec![
            Message::new(
                Uuid::new_v4().to_string(),
                Role::System,
                COMPACT_PROMPT.trim(),
            ),
            Message::new(Uuid::new_v4().to_string(), Role::User, transcript),
        ],
        tools: None,
        temperature: Some(crate::constants::COMPACTION_TEMPERATURE),
        max_tokens: None,
        model: config.model.clone(),
        thinking_level: Some(ThinkingLevel::Off),
        ..Default::default()
    };

    let stream = model.stream(request).await?;
    let response = ChatResponse::collect(stream).await?;
    let summary = response.content.trim().to_owned();
    if summary.is_empty() {
        return Err(AppError::Agent(
            "compaction returned an empty summary".into(),
        ));
    }

    let upto_message_id = history[split - 1].id.clone();
    Ok(Some(CompactionResult {
        state: CompactionState {
            summary,
            upto_message_id,
        },
        remaining: history[split..].to_vec(),
        compacted_count: split,
    }))
}

/// Cache-preserving compaction: delegates provider-specific cache rules (breakpoints, `tool_choice`,
/// thinking retention, `prompt_cache_key`) to [`ModelClient::compact`] while keeping history
/// splitting and summary validation provider-agnostic.
#[allow(clippy::too_many_arguments)]
pub async fn compact_with_prefix(
    model: &dyn ModelClient,
    prefix_messages: &[Message],
    existing_summary: Option<&str>,
    history: &[Message],
    tool_defs: Option<&[ToolDefinition]>,
    prompt_cache_key: Option<String>,
    config: &CompactionConfig,
) -> Result<Option<CompactionResult>> {
    if estimate_history_tokens(existing_summary, history) <= config.max_tokens {
        return Ok(None);
    }

    let split = safe_split_index(history, config.keep_recent);
    if split == 0 {
        return Ok(None);
    }

    run_prefix_compaction(
        model,
        prefix_messages,
        history,
        split,
        tool_defs,
        prompt_cache_key,
        config,
    )
    .await
    .map(Some)
}

/// Mid-loop overflow compaction: checks the full prompt `prefix_messages` against
/// `config.max_tokens` and shrinks `history` cleanly without splitting tool-call/result rounds.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn compact_for_overflow(
    model: &dyn ModelClient,
    prefix_messages: &[Message],
    history: &[Message],
    tool_defs: Option<&[ToolDefinition]>,
    prompt_cache_key: Option<String>,
    config: &CompactionConfig,
) -> Result<Option<CompactionResult>> {
    if estimate_messages_tokens(prefix_messages) <= config.max_tokens {
        return Ok(None);
    }

    let split = overflow_split_index(history, config.keep_recent, config.max_tokens);
    if split == 0 {
        return Ok(None);
    }

    run_prefix_compaction(
        model,
        prefix_messages,
        history,
        split,
        tool_defs,
        prompt_cache_key,
        config,
    )
    .await
    .map(Some)
}

async fn run_prefix_compaction(
    model: &dyn ModelClient,
    prefix_messages: &[Message],
    history: &[Message],
    split: usize,
    tool_defs: Option<&[ToolDefinition]>,
    prompt_cache_key: Option<String>,
    config: &CompactionConfig,
) -> Result<CompactionResult> {
    let summary = model
        .compact(CompactRequest {
            prefix_messages: prefix_messages.to_vec(),
            prompt: COMPACT_PROMPT.trim().to_owned(),
            tools: tool_defs.map(ToOwned::to_owned),
            model: config.model.clone(),
            thinking_level: config.thinking_level.clone(),
            prompt_cache_key,
            temperature: Some(crate::constants::COMPACTION_TEMPERATURE),
        })
        .await?
        .summary
        .trim()
        .to_owned();
    if summary.is_empty() {
        return Err(AppError::Agent(
            "compaction returned an empty summary".into(),
        ));
    }

    let upto_message_id = history[split - 1].id.clone();
    Ok(CompactionResult {
        state: CompactionState {
            summary,
            upto_message_id,
        },
        remaining: history[split..].to_vec(),
        compacted_count: split,
    })
}

fn format_transcript(existing_summary: Option<&str>, messages: &[Message]) -> String {
    let mut out = String::new();
    if let Some(summary) = existing_summary.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str("Previous summary:\n");
        out.push_str(summary);
        out.push_str("\n\nNew messages to fold in:\n");
    }
    for msg in messages {
        let label = match msg.role {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        };
        out.push_str(label);
        out.push_str(": ");
        if !msg.content.trim().is_empty() {
            out.push_str(msg.content.trim());
        }
        if let Some(calls) = &msg.tool_calls {
            for call in calls {
                if !out.ends_with(": ") {
                    out.push(' ');
                }
                out.push_str(&format!("[call {}({})]", call.name, call.arguments));
            }
        }
        out.push('\n');
    }
    out
}
