//! Provider-specific prompt cache policies and warm-prefix compaction request construction.
use std::time::Duration;

use rushdino_common::models::{Message, Role};

use crate::{
    constants::{ANTHROPIC_PRE_EXPIRY_IDLE, DEFAULT_PRE_EXPIRY_IDLE, OPENAI_PRE_EXPIRY_IDLE},
    provider::types::{ChatRequest, ChatResponse, ThinkingLevel, ToolDefinition, Usage},
};

/// Prompt-caching and compaction rules declared per provider (and model for multi-vendor gateways).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CachePolicy {
    /// Idle delay before the provider's prompt cache expires (`None` disables idle pre-expiry runs).
    pub pre_expiry_idle: Option<Duration>,
    /// Whether setting `tool_choice: "none"` (`tools_off = true`) preserves cached `messages`.
    /// OpenAI allows keeping `tools[]` with `tool_choice: "none"`; Anthropic invalidates `messages`.
    pub compact_tools_off: bool,
    /// Whether compaction must keep the session's `thinking_level` to avoid invalidating cached
    /// message prefixes (required on both Anthropic and OpenAI).
    pub preserve_thinking_on_compact: bool,
    /// Whether explicit `cache_breakpoint` / `cache_control: ephemeral` blocks are emitted.
    pub explicit_breakpoints: bool,
    /// Whether the transport supports `prompt_cache_key` routing.
    pub supports_cache_key: bool,
}

impl CachePolicy {
    /// Anthropic Messages API policy (5-minute ephemeral TTL, max 4 cache_control breakpoints,
    /// `tool_choice` and `thinking` must stay identical to the warm turn).
    pub const fn anthropic() -> Self {
        Self {
            pre_expiry_idle: Some(ANTHROPIC_PRE_EXPIRY_IDLE),
            compact_tools_off: false,
            preserve_thinking_on_compact: true,
            explicit_breakpoints: true,
            supports_cache_key: false,
        }
    }

    /// OpenAI Responses API policy (10-minute baseline TTL, `tool_choice: "none"` safe when
    /// `tools[]` stays unchanged, `reasoning.effort` must stay identical, `prompt_cache_key` supported).
    pub const fn openai() -> Self {
        Self {
            pre_expiry_idle: Some(OPENAI_PRE_EXPIRY_IDLE),
            compact_tools_off: true,
            preserve_thinking_on_compact: true,
            explicit_breakpoints: false,
            supports_cache_key: true,
        }
    }

    /// Conservative cross-provider fallback used for unknown gateway models and test mocks.
    pub const fn safe_default() -> Self {
        Self {
            pre_expiry_idle: Some(DEFAULT_PRE_EXPIRY_IDLE),
            compact_tools_off: false,
            preserve_thinking_on_compact: true,
            explicit_breakpoints: false,
            supports_cache_key: true,
        }
    }

    /// Resolves cache policy for a multi-vendor gateway model ID (OpenRouter / Vercel AI Gateway).
    pub fn gateway_for_model(model: &str) -> Self {
        let lower = model.trim().to_ascii_lowercase();
        if lower.starts_with("anthropic/") {
            Self::anthropic()
        } else if lower.starts_with("openai/") {
            Self::openai()
        } else {
            Self::safe_default()
        }
    }
}

/// Provider-agnostic input for a warm-cache conversation compaction pass.
#[derive(Debug, Clone, Default)]
pub struct CompactRequest {
    pub prefix_messages: Vec<Message>,
    pub prompt: String,
    pub tools: Option<Vec<ToolDefinition>>,
    pub model: Option<String>,
    pub thinking_level: ThinkingLevel,
    pub prompt_cache_key: Option<String>,
    pub temperature: Option<f32>,
}

/// Provider-agnostic output of a warm-cache conversation compaction pass, preserving usage and
/// timing metadata for cache-hit telemetry.
#[derive(Debug, Clone, Default)]
pub struct CompactResponse {
    pub summary: String,
    pub usage: Option<Usage>,
    pub ttft_ms: Option<i64>,
    pub total_ms: Option<i64>,
}

impl From<ChatResponse> for CompactResponse {
    fn from(response: ChatResponse) -> Self {
        Self {
            summary: response.content.trim().to_owned(),
            usage: response.usage,
            ttft_ms: response.ttft_ms,
            total_ms: response.total_ms,
        }
    }
}

impl CompactRequest {
    /// Translates this neutral compaction request into a [`ChatRequest`] tailored to `policy`.
    pub fn to_chat(&self, policy: CachePolicy) -> ChatRequest {
        let mut messages = self.prefix_messages.clone();
        if policy.explicit_breakpoints
            && let Some(last) = messages
                .iter_mut()
                .rev()
                .find(|m| m.role != Role::System && m.is_ephemeral != Some(true))
        {
            last.cache_breakpoint = Some(true);
        }

        let tail_instruction = if policy.compact_tools_off {
            format!(
                "[Compaction]\n{}\n\nSummarize the conversation so far, keeping durable facts, decisions, file paths, and open work while omitting raw tool outputs.",
                self.prompt.trim()
            )
        } else {
            format!(
                "[Compaction]\n{}\n\nDo not call any tools; reply with plain summary text only. Summarize the conversation so far, keeping durable facts, decisions, file paths, and open work while omitting raw tool outputs.",
                self.prompt.trim()
            )
        };
        messages.push(Message::new(
            "compaction-request",
            Role::User,
            tail_instruction,
        ));

        let tools = self
            .tools
            .as_deref()
            .filter(|t| !t.is_empty())
            .map(ToOwned::to_owned);
        let has_tools = tools.is_some();

        ChatRequest {
            messages,
            tools,
            tools_off: has_tools && policy.compact_tools_off,
            temperature: self.temperature,
            max_tokens: None,
            model: self.model.clone(),
            thinking_level: Some(if policy.preserve_thinking_on_compact {
                self.thinking_level.clone()
            } else {
                ThinkingLevel::Off
            }),
            prompt_cache_key: if policy.supports_cache_key {
                self.prompt_cache_key.clone()
            } else {
                None
            },
        }
    }
}
