mod anthropic;
pub mod catalog;
mod http;
mod openai;
pub mod opencode;
pub mod subscription_quota;
pub mod tier;
pub mod types;

use tokio::sync::mpsc;

use rushdino_common::Result;
use types::{ChatChunk, ChatRequest, ChatResponse, ProviderConfig};

pub use anthropic::AnthropicProvider;
pub use openai::completions::CompletionsProvider;
pub use openai::OpenAIHybridProvider;
pub use opencode::OpenCodeProvider;
pub use tier::{ModelTier, ResolvedModel};

/// Rough token count used wherever no tokenizer runs: a quarter of the characters, at least one.
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() / 4).max(1)
}

/// Vercel AI Gateway's OpenAI-compatible endpoint.
pub const VERCEL_BASE_URL: &str = "https://ai-gateway.vercel.sh/v1";

/// Whether an OpenAI base URL selects the official API endpoint.
pub fn is_official_openai_base_url(base_url: Option<&str>) -> bool {
    base_url
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .is_none_or(|url| {
            url.trim_end_matches('/')
                .eq_ignore_ascii_case("https://api.openai.com/v1")
        })
}

/// Backward-compat alias — other crates import `rushdino_providers::Provider`.
pub type Provider = ProviderService;

#[derive(Clone)]
pub enum ProviderService {
    Ollama(CompletionsProvider),
    OpenAI(OpenAIHybridProvider),
    OpenRouter(CompletionsProvider),
    Anthropic(AnthropicProvider),
    OpenCode(OpenCodeProvider),
    Vercel(CompletionsProvider),
}

impl ProviderService {
    pub fn from_config(config: &ProviderConfig) -> Result<Self> {
        match config {
            ProviderConfig::Ollama {
                base_url,
                model,
                api_key,
            } => Ok(Self::Ollama(CompletionsProvider::new(
                base_url.clone(),
                model.clone(),
                api_key.clone(),
                Some("ollama".to_owned()),
            ))),
            ProviderConfig::OpenAI {
                auth,
                model,
                base_url,
            } => {
                let base_url = base_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("https://api.openai.com/v1")
                    .to_owned();
                Ok(Self::OpenAI(OpenAIHybridProvider::new(
                    base_url,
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
                    .unwrap_or("https://openrouter.ai/api/v1")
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
            Self::Ollama(p) => p.chat(request).await,
            Self::OpenAI(p) => p.chat(request).await,
            Self::OpenRouter(p) | Self::Vercel(p) => p.chat(request).await,
            Self::Anthropic(p) => p.chat(request).await,
            Self::OpenCode(p) => p.chat(request).await,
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
        match self {
            Self::Ollama(p) => {
                p.stream_chat(
                    request,
                    openai::completions::CompletionsStreamOptions::default(),
                )
                .await
            }
            Self::OpenAI(p) => p.stream_chat(request).await,
            Self::OpenRouter(p) | Self::Vercel(p) => {
                let reasoning_effort = request
                    .thinking_level
                    .as_ref()
                    .and_then(|level| level.openai_reasoning_effort())
                    .map(str::to_owned);
                p.stream_chat(
                    request,
                    openai::completions::CompletionsStreamOptions {
                        reasoning_effort,
                        ..Default::default()
                    },
                )
                .await
            }
            Self::Anthropic(p) => p.stream_chat(request).await,
            Self::OpenCode(p) => p.stream_chat(request).await,
        }
    }

    /// Stable provider name recorded with traces, usage and run snapshots.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Ollama(_) => "ollama",
            Self::OpenAI(_) => "openai",
            Self::OpenRouter(_) => "openrouter",
            Self::Vercel(_) => "vercel",
            Self::Anthropic(_) => "anthropic",
            Self::OpenCode(_) => "opencode",
        }
    }

    /// Subscription/OAuth auth: calls cost nothing per call.
    pub fn subscription_auth(&self) -> bool {
        match self {
            Self::Ollama(_) => false,
            Self::OpenAI(p) => p.is_codex(),
            Self::OpenRouter(_) | Self::Vercel(_) => false,
            Self::Anthropic(p) => p.is_oauth(),
            Self::OpenCode(p) => p.plan() == opencode::OpenCodePlan::Go,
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
            Self::Ollama(_) => (Kind::Ollama, AuthMethod::None),
            Self::OpenAI(p) => (
                Kind::OpenAI,
                if p.is_codex() {
                    AuthMethod::OAuth
                } else {
                    AuthMethod::ApiKey
                },
            ),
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

    /// Whether `model` may be pinned on this profile.
    pub fn check_pinned_model(&self, model: &str) -> std::result::Result<(), String> {
        if self.has_custom_endpoint() {
            return tier::check_model_name(model);
        }
        if let Self::OpenCode(p) = self {
            return p.check_model(model.trim());
        }
        let (kind, auth) = self.kind_and_auth();
        tier::check_pinned_model(&kind, &auth, model)
    }

    fn has_custom_endpoint(&self) -> bool {
        match self {
            Self::OpenAI(p) => !p.uses_official_endpoint(),
            Self::Anthropic(p) => p.base_url.as_deref().is_some_and(|url| {
                !url.trim_end_matches('/')
                    .eq_ignore_ascii_case("https://api.anthropic.com")
            }),
            _ => false,
        }
    }

    pub fn model(&self) -> &str {
        match self {
            Self::Ollama(p) => &p.model,
            Self::OpenAI(p) => p.model(),
            Self::OpenRouter(p) | Self::Vercel(p) => &p.model,
            Self::Anthropic(p) => &p.model,
            Self::OpenCode(p) => p.model(),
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
