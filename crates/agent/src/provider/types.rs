//! Core request, response, streaming chunk, model metadata, and provider configuration types.
use std::{str::FromStr, sync::Arc};

use async_trait::async_trait;
use rushdino_common::{
    AppError, ProviderFailure, Result, RichContent,
    models::{Message, ToolCall},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u32>,
}

impl Usage {
    /// Prompt-cache hit ratio (`cache_read_tokens / prompt_tokens`) in `0.0..=1.0`, or `None`
    /// when the provider did not report `cache_read_tokens` or input tokens were zero.
    pub fn cache_hit_rate(&self) -> Option<f64> {
        let cached = self.cache_read_tokens? as f64;
        if self.prompt_tokens == 0 {
            return None;
        }
        Some((cached / self.prompt_tokens as f64).clamp(0.0, 1.0))
    }
}

/// Unified reasoning / thinking effort across providers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    Off,
    Minimal,
    #[default]
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Adaptive,
}

impl ThinkingLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Adaptive => "adaptive",
        }
    }

    pub fn openai_reasoning_effort(&self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Minimal => Some("minimal"),
            Self::Low => Some("low"),
            Self::Medium | Self::Adaptive => Some("medium"),
            Self::High => Some("high"),
            Self::Xhigh => Some("xhigh"),
            Self::Max => Some("max"),
        }
    }

    pub fn anthropic_budget_tokens(&self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Minimal => Some(1_024),
            Self::Low => Some(2_048),
            Self::Medium => Some(8_192),
            Self::High | Self::Xhigh | Self::Max | Self::Adaptive => Some(16_384),
        }
    }
}

impl FromStr for ThinkingLevel {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "minimal" => Ok(Self::Minimal),
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            "xhigh" => Ok(Self::Xhigh),
            "max" => Ok(Self::Max),
            "adaptive" => Ok(Self::Adaptive),
            other => Err(AppError::Validation(format!(
                "invalid reasoning effort '{other}' (expected off, minimal, low, medium, high, xhigh, max, or adaptive)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    pub tools: Option<Vec<ToolDefinition>>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<String>,
    #[serde(skip)]
    pub tools_off: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub rich_content: Option<RichContent>,
    pub usage: Option<Usage>,
    pub finish_reason: String,
    #[serde(default)]
    pub total_ms: Option<i64>,
    #[serde(default)]
    pub ttft_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_content: Option<Vec<Value>>,
}

impl ChatResponse {
    /// Collects a full [`ChatChunk`] stream into one [`ChatResponse`].
    pub async fn collect(mut stream: mpsc::Receiver<ChatChunk>) -> Result<Self> {
        let mut response = Self {
            content: String::new(),
            tool_calls: Vec::new(),
            rich_content: None,
            usage: None,
            finish_reason: "stop".to_owned(),
            total_ms: None,
            ttft_ms: None,
            thinking: None,
            anthropic_content: None,
        };
        while let Some(chunk) = stream.recv().await {
            if let Some(error) = chunk.error {
                return Err(AppError::ProviderFailed(error));
            }
            response.content.push_str(&chunk.delta);
            response.tool_calls.extend(chunk.tool_calls);
            if let Some(delta) = chunk.thinking_delta {
                response.thinking.get_or_insert_default().push_str(&delta);
            }
            if let Some(blocks) = chunk.anthropic_content {
                response
                    .anthropic_content
                    .get_or_insert_default()
                    .extend(blocks);
            }
            if chunk.usage.is_some() {
                response.usage = chunk.usage;
            }
            if let Some(reason) = chunk.finish_reason {
                response.finish_reason = reason;
            }
            if chunk.done {
                response.total_ms = chunk.total_ms;
                response.ttft_ms = chunk.ttft_ms;
                return Ok(response);
            }
        }
        Err(AppError::ProviderFailed(ProviderFailure::stream(
            "stream ended before completion",
        )))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatChunk {
    pub delta: String,
    pub tool_calls: Vec<ToolCall>,
    pub done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_delta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_content: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ProviderFailure>,
}

impl ChatChunk {
    fn empty() -> Self {
        Self {
            delta: String::new(),
            tool_calls: Vec::new(),
            done: false,
            finish_reason: None,
            usage: None,
            thinking_delta: None,
            anthropic_content: None,
            total_ms: None,
            ttft_ms: None,
            error: None,
        }
    }

    pub fn text(delta: impl Into<String>) -> Self {
        Self {
            delta: delta.into(),
            ..Self::empty()
        }
    }

    pub fn thinking(delta: impl Into<String>) -> Self {
        Self {
            thinking_delta: Some(delta.into()),
            ..Self::empty()
        }
    }

    pub fn calls(tool_calls: Vec<ToolCall>) -> Self {
        Self {
            tool_calls,
            ..Self::empty()
        }
    }

    pub fn end() -> Self {
        Self {
            done: true,
            ..Self::empty()
        }
    }

    pub fn failed(error: ProviderFailure) -> Self {
        Self {
            error: Some(error),
            ..Self::end()
        }
    }
}

/// Metadata for one selectable model from either a static list or a live provider `/models` call.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_reasoning: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_free: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_at: Option<i64>,
}

/// Async OAuth token supplier so `rushdino-agent` stays decoupled from server OAuth flows.
#[async_trait]
pub trait TokenProvider: Send + Sync + std::fmt::Debug {
    async fn valid_token(&self) -> Result<String>;
}

#[derive(Debug, Clone)]
pub enum OpenAIAuth {
    Codex {
        access_token: String,
    },
    CodexProfile {
        token_provider: Arc<dyn TokenProvider>,
    },
}

impl OpenAIAuth {
    pub async fn oauth_token(&self) -> Result<String> {
        match self {
            Self::Codex { access_token } => Ok(access_token.trim().to_owned()),
            Self::CodexProfile { token_provider } => token_provider.valid_token().await,
        }
    }
}

#[derive(Debug, Clone)]
pub enum AnthropicAuth {
    ApiKey {
        api_key: String,
    },
    OAuth {
        access_token: String,
    },
    OAuthProfile {
        token_provider: Arc<dyn TokenProvider>,
    },
}

impl AnthropicAuth {
    pub async fn oauth_token(&self) -> Result<String> {
        match self {
            Self::OAuth { access_token } => Ok(access_token.trim().to_owned()),
            Self::OAuthProfile { token_provider } => token_provider.valid_token().await,
            Self::ApiKey { .. } => Err(AppError::Validation("OAuth auth required".into())),
        }
    }
}

#[derive(Debug, Clone)]
pub enum ProviderConfig {
    OpenAI {
        auth: OpenAIAuth,
        model: String,
        base_url: Option<String>,
    },
    Anthropic {
        auth: AnthropicAuth,
        model: String,
        base_url: Option<String>,
    },
    OpenRouter {
        model: String,
        api_key: String,
        base_url: Option<String>,
    },
    Vercel {
        model: String,
        api_key: String,
        base_url: Option<String>,
    },
}
