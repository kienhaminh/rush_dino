mod anthropic;
pub mod catalog;
pub mod cli_headless;
mod http;
mod openai;
pub mod opencode;
pub mod subscription_quota;
pub mod tier;
pub mod types;

use tokio::sync::mpsc;

use rushdino_common::Result;
use types::{ChatChunk, ChatRequest, ChatResponse, ProviderConfig};

/// A reviewed, short-lived observation of one desktop window. Never serialized
/// into a request, propagated to a reviewer, or pooled with the socket.
#[async_trait::async_trait]
pub trait WindowFeed: Send {
    async fn poll(&mut self) -> Result<Option<(String, rushdino_common::models::ToolImage)>>;
}

pub use anthropic::AnthropicProvider;
pub use cli_headless::CliHeadlessProvider;
pub use openai::codex_responses::{chatgpt_models_request, CHATGPT_MODELS_URL};
pub use openai::completions::CompletionsProvider;
pub use openai::OpenAIHybridProvider;
pub use opencode::OpenCodeProvider;
pub use tier::{ModelTier, ResolvedModel};

/// Rough token count used wherever no tokenizer runs: a quarter of the characters, at least one.
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() / 4).max(1)
}

fn model_supports_native_audio(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    [
        "gemini-2",
        "gemini-3",
        "gpt-4o-audio",
        "gpt-4o-mini-audio",
        "gpt-audio",
        "voxtral",
        "qwen2.5-omni",
        "qwen-omni",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// OpenRouter's OpenAI-compatible endpoint.
pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
/// Vercel AI Gateway's OpenAI-compatible endpoint.
pub const VERCEL_BASE_URL: &str = "https://ai-gateway.vercel.sh/v1";

/// Backward-compat alias — other crates import `rushdino_providers::Provider`.
pub type Provider = ProviderService;

// Built once per run and cloned rarely, so OpenCode's larger variant is not worth a box.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum ProviderService {
    OpenAI(OpenAIHybridProvider),
    OpenRouter(CompletionsProvider),
    Anthropic(AnthropicProvider),
    OpenCode(OpenCodeProvider),
    Vercel(CompletionsProvider),
    CliHeadless(CliHeadlessProvider),
}

impl ProviderService {
    /// Whether the model sees a picture in a tool result. Antigravity saves it to a file and
    /// gives its model the path, which RushDino keeps it from opening.
    pub fn supports_tool_images(&self) -> bool {
        !matches!(self, Self::CliHeadless(p) if p.backend == types::CliBackendKind::Antigravity)
    }

    /// Whether this transport accepts native PDF documents on `Role::User` messages.
    pub fn supports_native_pdf(&self) -> bool {
        match self {
            Self::Anthropic(_) | Self::OpenAI(_) | Self::OpenRouter(_) | Self::Vercel(_) => true,
            Self::OpenCode(p) => p.supports_native_pdf(),
            Self::CliHeadless(p) => matches!(
                p.backend,
                types::CliBackendKind::Claude | types::CliBackendKind::OpenCode
            ),
        }
    }

    /// Whether this provider and model accept native audio on `Role::User` messages.
    pub fn supports_native_audio(&self) -> bool {
        self.supports_native_audio_for_model(self.model())
    }

    /// A per-chat model selection can differ from the provider default.
    pub fn supports_native_audio_for_model(&self, model: &str) -> bool {
        match self {
            Self::OpenAI(_) => model.trim() == "gpt-6.3-astra",
            Self::OpenRouter(_) | Self::Vercel(_) => model_supports_native_audio(model),
            Self::CliHeadless(p) if p.backend == types::CliBackendKind::OpenCode => {
                model_supports_native_audio(&p.model)
            }
            _ => false,
        }
    }

    /// OpenCode accepts user files, but its MCP bridge only inlines images and PDFs.
    pub fn supports_tool_audio(&self, model: &str) -> bool {
        !self.is_cli_headless() && self.supports_native_audio_for_model(model)
    }

    pub fn from_config(config: &ProviderConfig) -> Result<Self> {
        match config {
            ProviderConfig::OpenAI {
                auth,
                model,
                base_url,
            } => {
                // Codex has a fixed endpoint; only a test build's loopback mock reads this.
                Ok(Self::OpenAI(OpenAIHybridProvider::new(
                    base_url.clone().unwrap_or_default(),
                    model.clone(),
                    auth.clone(),
                )))
            }
            ProviderConfig::OpenRouter {
                model,
                api_key,
                base_url,
            } => {
                let base_url = base_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(OPENROUTER_BASE_URL)
                    .trim_end_matches('/')
                    .to_owned();
                Ok(Self::OpenRouter(CompletionsProvider::new(
                    base_url,
                    model.clone(),
                    Some(api_key.clone()),
                    Some("openrouter".to_owned()),
                )))
            }
            ProviderConfig::Vercel {
                model,
                api_key,
                base_url,
            } => Ok(Self::Vercel(CompletionsProvider::new(
                base_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(VERCEL_BASE_URL)
                    .trim_end_matches('/')
                    .to_owned(),
                model.clone(),
                Some(api_key.clone()),
                Some("vercel".to_owned()),
            ))),
            ProviderConfig::Anthropic {
                model,
                auth,
                base_url,
            } => Ok(Self::Anthropic(
                AnthropicProvider::new(model.clone(), auth.clone()).with_base_url(base_url.clone()),
            )),
            ProviderConfig::OpenCode {
                model,
                api_key,
                base_url,
                routes,
            } => Ok(Self::OpenCode(OpenCodeProvider::new(
                base_url.as_deref(),
                model.clone(),
                api_key.clone(),
                routes.clone(),
            )?)),
            ProviderConfig::CliHeadless {
                backend,
                binary,
                home,
                model,
            } => Ok(Self::CliHeadless(CliHeadlessProvider::new(
                backend.clone(),
                binary.clone(),
                home.clone(),
                model.clone(),
            ))),
        }
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        let tool_names: Vec<&str> = request
            .tools
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        tracing::debug!(
            model = self.model(),
            messages = request.messages.len(),
            tools = ?tool_names,
            "provider chat request"
        );

        let response = match self {
            Self::OpenAI(p) => p.chat(request).await,
            Self::OpenRouter(p) | Self::Vercel(p) => p.chat(request).await,
            Self::Anthropic(p) => p.chat(request).await,
            Self::OpenCode(p) => p.chat(request).await,
            Self::CliHeadless(p) => p.chat(request).await,
        }?;

        tracing::debug!(
            tool_calls = response.tool_calls.len(),
            tool_call_names = ?response.tool_calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            content_len = response.content.len(),
            "provider chat response"
        );

        Ok(response)
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.stream_with_window(request, None).await
    }

    pub async fn stream_with_window(
        &self,
        request: ChatRequest,
        window: Option<Box<dyn crate::WindowFeed>>,
    ) -> Result<mpsc::Receiver<ChatChunk>> {
        match self {
            Self::OpenAI(p) => p.stream_with_window(request, window).await,
            Self::OpenRouter(p) | Self::Vercel(p) => {
                let reasoning_effort = request
                    .thinking_level
                    .as_ref()
                    .and_then(|level| level.openai_reasoning_effort())
                    .map(str::to_owned);
                p.stream_chat(
                    request,
                    openai::completions::CompletionsStreamOptions { reasoning_effort },
                )
                .await
            }
            Self::Anthropic(p) => p.stream_chat(request).await,
            Self::OpenCode(p) => p.stream_chat(request).await,
            Self::CliHeadless(p) => p.stream_chat(request).await,
        }
    }

    /// Whether this provider runs through an external headless CLI subprocess rather than direct HTTP.
    pub fn is_cli_headless(&self) -> bool {
        matches!(self, Self::CliHeadless(_))
    }

    /// Whether a no-tools, no-MCP request using `ChannelRestricted` can be used for an
    /// isolated model decision. Claude and Antigravity explicitly disable their native tools
    /// and MCP in this configuration. Other CLI adapters have not established that contract.
    pub fn supports_isolated_no_tools(&self) -> bool {
        match self {
            Self::CliHeadless(provider) => matches!(
                provider.backend,
                types::CliBackendKind::Claude | types::CliBackendKind::Antigravity
            ),
            _ => true,
        }
    }

    /// Stable provider name recorded with traces, usage and run snapshots.
    pub fn label(&self) -> &'static str {
        match self {
            Self::OpenAI(_) => "openai",
            Self::OpenRouter(_) => "openrouter",
            Self::Vercel(_) => "vercel",
            Self::Anthropic(_) => "anthropic",
            Self::OpenCode(_) => "opencode",
            Self::CliHeadless(p) => p.backend.label(),
        }
    }

    /// The provider and sign-in method of this profile, for choosing models from the catalog.
    pub fn kind_and_auth(
        &self,
    ) -> (
        rushdino_common::config::Provider,
        rushdino_common::config::AuthMethod,
    ) {
        use rushdino_common::config::{AuthMethod, Provider as Kind};
        match self {
            Self::OpenAI(_) => (Kind::OpenAI, AuthMethod::OAuth),
            Self::OpenRouter(_) => (Kind::OpenRouter, AuthMethod::ApiKey),
            Self::Vercel(_) => (Kind::Vercel, AuthMethod::ApiKey),
            Self::Anthropic(p) => (
                Kind::Anthropic,
                if p.is_oauth() {
                    AuthMethod::OAuth
                } else {
                    AuthMethod::ApiKey
                },
            ),
            Self::OpenCode(_) => (Kind::OpenCode, AuthMethod::ApiKey),
            Self::CliHeadless(p) => (p.backend.provider_kind(), AuthMethod::Cli),
        }
    }

    /// The model a tier stands for on this profile.
    pub fn resolve_tier(&self, tier: ModelTier) -> ResolvedModel {
        if self.has_custom_endpoint() {
            return ResolvedModel {
                model: self.model().to_owned(),
                reason: "this provider runs its chosen model for every tier".to_owned(),
            };
        }
        let (kind, auth) = self.kind_and_auth();
        tier::resolve_tier(&kind, &auth, tier, self.model())
    }

    /// The tier `model` stands for on this profile, if any.
    pub fn tier_of(&self, model: &str) -> Option<ModelTier> {
        if self.has_custom_endpoint() {
            return None;
        }
        let (kind, auth) = self.kind_and_auth();
        tier::tier_of(&kind, &auth, model)
    }

    /// `tier`, lowered so it never stands for a costlier model than `ceiling`, the caller's model.
    pub fn cap_tier(&self, tier: ModelTier, ceiling: &str) -> ModelTier {
        if self.has_custom_endpoint() {
            return tier;
        }
        let (kind, auth) = self.kind_and_auth();
        tier::cap_tier(&kind, &auth, tier, ceiling)
    }

    /// Whether the connection overrides this provider's official endpoint.
    pub fn has_custom_endpoint(&self) -> bool {
        match self {
            Self::OpenAI(p) => !p.is_codex(),
            Self::OpenRouter(p) => !p
                .base_url
                .trim_end_matches('/')
                .eq_ignore_ascii_case(OPENROUTER_BASE_URL),
            Self::Vercel(p) => !p
                .base_url
                .trim_end_matches('/')
                .eq_ignore_ascii_case(VERCEL_BASE_URL),
            Self::Anthropic(p) => p.base_url.as_deref().is_some_and(|url| {
                !url.trim_end_matches('/')
                    .eq_ignore_ascii_case("https://api.anthropic.com")
            }),
            Self::OpenCode(p) => p.has_custom_endpoint(),
            Self::CliHeadless(_) => false,
        }
    }

    pub fn model(&self) -> &str {
        match self {
            Self::OpenAI(p) => p.model(),
            Self::OpenRouter(p) | Self::Vercel(p) => &p.model,
            Self::Anthropic(p) => &p.model,
            Self::OpenCode(p) => p.model(),
            Self::CliHeadless(p) => &p.model,
        }
    }
}

/// Runs a stream reader until it ends or the caller drops the receiver.
pub(crate) fn spawn_stream<F>(caller: mpsc::Sender<ChatChunk>, reader: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        tokio::select! {
            () = caller.closed() => {}
            () = reader => {}
        }
    });
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "stall_tests.rs"]
mod stall_tests;
