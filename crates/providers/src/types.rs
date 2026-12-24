use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use rushdino_common::{
    models::{Message, ToolCall},
    RichContent,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    /// All input tokens, cached ones included.
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
    /// `None` when the provider does not report prompt caching.
    #[serde(default)]
    pub cache_read_tokens: Option<u32>,
    #[serde(default)]
    pub cache_write_tokens: Option<u32>,
    /// Prompt plus completion of the last provider call in a turn.
    #[serde(default)]
    pub context_tokens: Option<u32>,
}

/// Unified thinking/reasoning level across all providers.
///
/// - OpenAI: maps to `reasoning_effort` ("minimal"…"max") or an omitted override.
/// - Anthropic: maps to `thinking.budget_tokens` (token-based) or effort level (adaptive models).
/// - Supported effort levels depend on the model and transport; see the catalog.
/// - "adaptive" lets the model choose its own reasoning depth.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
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
    /// Token budget for Anthropic token-based thinking (non-adaptive models).
    pub fn anthropic_budget_tokens(&self) -> Option<u32> {
        match self {
            ThinkingLevel::Off => None,
            ThinkingLevel::Minimal => Some(1024),
            ThinkingLevel::Low => Some(2048),
            ThinkingLevel::Medium => Some(8192),
            ThinkingLevel::High
            | ThinkingLevel::Xhigh
            | ThinkingLevel::Max
            | ThinkingLevel::Adaptive => Some(16384),
        }
    }

    /// Native effort level for Anthropic adaptive thinking models.
    /// Returns `None` for `Off`.
    pub fn anthropic_effort(&self) -> Option<&'static str> {
        match self {
            ThinkingLevel::Off => None,
            ThinkingLevel::Minimal | ThinkingLevel::Low => Some("low"),
            ThinkingLevel::Medium | ThinkingLevel::Adaptive => Some("medium"),
            ThinkingLevel::High => Some("high"),
            ThinkingLevel::Xhigh => Some("xhigh"),
            ThinkingLevel::Max => Some("max"),
        }
    }

    /// OpenAI `reasoning_effort` string. Returns `None` for `Off`.
    pub fn openai_reasoning_effort(&self) -> Option<&'static str> {
        match self {
            ThinkingLevel::Off => None,
            ThinkingLevel::Minimal => Some("minimal"),
            ThinkingLevel::Low => Some("low"),
            ThinkingLevel::Medium | ThinkingLevel::Adaptive => Some("medium"),
            ThinkingLevel::High => Some("high"),
            ThinkingLevel::Xhigh => Some("xhigh"),
            ThinkingLevel::Max => Some("max"),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ThinkingLevel::Off => "off",
            ThinkingLevel::Minimal => "minimal",
            ThinkingLevel::Low => "low",
            ThinkingLevel::Medium => "medium",
            ThinkingLevel::High => "high",
            ThinkingLevel::Xhigh => "xhigh",
            ThinkingLevel::Max => "max",
            ThinkingLevel::Adaptive => "adaptive",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(ThinkingLevel::Off),
            "minimal" => Some(ThinkingLevel::Minimal),
            "low" => Some(ThinkingLevel::Low),
            "medium" => Some(ThinkingLevel::Medium),
            "high" => Some(ThinkingLevel::High),
            "xhigh" => Some(ThinkingLevel::Xhigh),
            "max" => Some(ThinkingLevel::Max),
            "adaptive" => Some(ThinkingLevel::Adaptive),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CliBackendKind {
    Claude,
    Antigravity,
    Codex,
    OpenCode,
}

impl CliBackendKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Claude => "anthropic",
            Self::Antigravity => "antigravity",
            Self::Codex => "openai",
            Self::OpenCode => "opencode",
        }
    }

    pub fn provider_kind(&self) -> rushdino_common::config::Provider {
        match self {
            Self::Claude => rushdino_common::config::Provider::Anthropic,
            Self::Antigravity => rushdino_common::config::Provider::Antigravity,
            Self::Codex => rushdino_common::config::Provider::OpenAI,
            Self::OpenCode => rushdino_common::config::Provider::OpenCode,
        }
    }
}

/// Loopback MCP bridge exposed by `rushdino-agent` to a single headless CLI turn.
#[derive(Debug, Clone)]
pub struct McpBridgeEndpoint {
    pub url: String,
    pub bearer_token: String,
    pub server_name: String,
    pub tool_names: Vec<String>,
}

/// How a headless CLI is set up for one request. A CLI's own built-in tools (its shell, file
/// reads and edits, web access) are off on every call, whatever the operator's personal CLI config
/// says: the CLI acts only through RushDino's tools on the MCP bridge, which run under
/// RushDino's own sandbox. RushDino picks the variant for each turn and every CLI adapter turns it
/// into that CLI's own flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CliSandbox {
    /// An outside-channel turn: also isolate what the adapter can of the operator's personal CLI
    /// setup (config, plugins, slash commands) and start in an empty folder.
    ChannelRestricted,
    /// Start in an empty folder. Requests without a turn workspace: background calls and Main
    /// outside a Space, whose workspace is the runtime home.
    #[default]
    Scratch,
    /// Start in `root`, the turn's workspace (its Space folder or a teammate's own folder), so a
    /// CLI that reads project instructions from where it starts (Codex's AGENTS.md) finds them.
    /// Changes there still go through RushDino's tools.
    Workspace { root: std::path::PathBuf },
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_layers: Option<Vec<String>>,
    #[serde(skip)]
    pub mcp_bridge: Option<McpBridgeEndpoint>,
    /// How a headless CLI is set up for this request. Ignored by providers that are not local
    /// CLIs.
    #[serde(skip)]
    pub cli_sandbox: CliSandbox,
    /// Keep the tools defined but let the model call none of them (`tool_choice` none): the
    /// last step of a run at its tool limit, where the bot answers from what it has. The tools
    /// stay in the request because a history holding tool calls needs them.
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
    /// Wall-clock milliseconds for the entire provider call. Set by each provider after response completes.
    #[serde(default)]
    pub total_ms: Option<i64>,
    /// Milliseconds from request sent to first token received (streaming only).
    #[serde(default)]
    pub ttft_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_content: Option<Vec<serde_json::Value>>,
}

impl ChatResponse {
    /// Drains a provider stream into one response.
    pub async fn collect(
        mut stream: tokio::sync::mpsc::Receiver<ChatChunk>,
    ) -> rushdino_common::Result<Self> {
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
        let mut aside = String::new();
        while let Some(chunk) = stream.recv().await {
            if let Some(error) = chunk.error {
                return Err(rushdino_common::AppError::ProviderFailed(error));
            }
            if chunk.was_aside {
                aside = std::mem::take(&mut response.content);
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
                if response.content.trim().is_empty() {
                    response.content = aside;
                }
                response.total_ms = chunk.total_ms;
                response.ttft_ms = chunk.ttft_ms;
                return Ok(response);
            }
        }
        Err(rushdino_common::AppError::ProviderFailed(
            rushdino_common::ProviderFailure::stream("stream ended before the response finished"),
        ))
    }
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatChunk {
    pub delta: String,
    /// The text so far was said on the way to a tool call, which a coding CLI makes within one
    /// stream. It is not part of the answer.
    #[serde(default)]
    pub was_aside: bool,
    pub tool_calls: Vec<ToolCall>,
    pub done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_delta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_content: Option<Vec<serde_json::Value>>,
    /// Wall-clock milliseconds for the entire provider call (set on the final done chunk).
    #[serde(default)]
    pub total_ms: Option<i64>,
    /// Milliseconds from request sent to first token received (set on the final done chunk, streaming only).
    #[serde(default)]
    pub ttft_ms: Option<i64>,
    /// Set on the final chunk when the provider call failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<rushdino_common::ProviderFailure>,
}

impl ChatChunk {
    fn empty() -> Self {
        Self {
            delta: String::new(),
            was_aside: false,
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

    pub fn aside() -> Self {
        Self {
            was_aside: true,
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

    pub fn failed(error: rushdino_common::ProviderFailure) -> Self {
        Self {
            error: Some(error),
            ..Self::end()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub context_window: Option<u32>,
    pub is_reasoning: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openrouter: Option<OpenRouterModelInfo>,
    /// Set when the catalog knows the model costs nothing per token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_free: Option<bool>,
    /// When the model was released, in Unix seconds, when the catalog says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRouterModelInfo {
    pub is_free: bool,
    pub is_stealth: bool,
    pub created_at: Option<i64>,
    pub free_detected_at: Option<i64>,
}

/// Async OAuth token provider supplied by the auth/runtime layer so `rushdino-providers`
/// stays decoupled from `rushdino-auth`.
#[async_trait::async_trait]
pub trait TokenProvider: Send + Sync + std::fmt::Debug {
    async fn valid_token(&self) -> rushdino_common::Result<String>;
}

/// Authentication for OpenAI, which connects only by subscription sign-in.
/// - `Codex`: static ChatGPT OAuth token (used in tests/direct construction)
/// - `CodexProfile`: profile-backed token resolved via [`TokenProvider`]
#[derive(Debug, Clone)]
pub enum OpenAIAuth {
    Codex {
        access_token: String,
    },
    CodexProfile {
        token_provider: std::sync::Arc<dyn TokenProvider>,
    },
}

impl OpenAIAuth {
    pub async fn oauth_token(&self) -> rushdino_common::Result<String> {
        match self {
            Self::Codex { access_token } => Ok(access_token.trim().to_owned()),
            Self::CodexProfile { token_provider } => token_provider.valid_token().await,
        }
    }
}

/// Authentication method for Anthropic providers.
/// - `ApiKey`: standard API key sent as `x-api-key` header
/// - `OAuth`: OAuth access token sent as `Authorization: Bearer` header
/// - `OAuthProfile`: profile-backed token resolved via [`TokenProvider`]
#[derive(Debug, Clone)]
pub enum AnthropicAuth {
    ApiKey {
        api_key: String,
    },
    OAuth {
        access_token: String,
    },
    /// A pinned connection whose token is resolved again before every request.
    OAuthProfile {
        token_provider: std::sync::Arc<dyn TokenProvider>,
    },
}

impl AnthropicAuth {
    pub async fn oauth_token(&self) -> rushdino_common::Result<String> {
        match self {
            Self::OAuth { access_token } => Ok(access_token.trim().to_owned()),
            Self::OAuthProfile { token_provider } => token_provider.valid_token().await,
            Self::ApiKey { .. } => Err(rushdino_common::AppError::Validation(
                "OAuth profile required".into(),
            )),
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
    OpenRouter {
        model: String,
        api_key: String,
        base_url: Option<String>,
    },
    Anthropic {
        auth: AnthropicAuth,
        model: String,
        base_url: Option<String>,
    },
    /// Vercel AI Gateway; `base_url` defaults to `https://ai-gateway.vercel.sh/v1`.
    Vercel {
        model: String,
        api_key: String,
        base_url: Option<String>,
    },
    /// OpenCode Zen, or OpenCode Go when `base_url` ends in `/go`. `routes` is the synced
    /// catalog's model → wire API map; models it lacks fall back to the bundled snapshot.
    OpenCode {
        model: String,
        api_key: String,
        base_url: Option<String>,
        routes: BTreeMap<String, crate::opencode::OpenCodeApi>,
    },
    /// Headless local CLI backend (`claude`, `agy`, `codex`, `opencode`) authenticated by the
    /// operator's own CLI login without extracting credentials.
    CliHeadless {
        backend: CliBackendKind,
        binary: std::path::PathBuf,
        home: std::path::PathBuf,
        model: String,
    },
}
