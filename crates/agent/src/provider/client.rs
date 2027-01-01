//! Unified direct-HTTP LLM provider facade and [`ModelClient`] adapter.
use async_trait::async_trait;
use rushdino_common::{Result, config::Provider as ProviderKind};
use tokio::sync::mpsc;

use crate::react_loop::ModelClient;

use super::{
    cache::{CachePolicy, CompactRequest, CompactResponse},
    catalog,
    transports::{
        claude::AnthropicTransport, openai::OpenAICodexTransport, openrouter::OpenRouterTransport,
        vercel::VercelTransport,
    },
    types::{ChatChunk, ChatRequest, ChatResponse, ModelInfo, ProviderConfig},
};

/// Rough token estimate (~4 characters per token, minimum 1).
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() / 4).max(1)
}

/// Unified direct-HTTP LLM provider facade for OpenAI, Claude, OpenRouter, and Vercel AI Gateway.
#[derive(Clone)]
pub enum Provider {
    OpenAI(OpenAICodexTransport),
    Claude(AnthropicTransport),
    OpenRouter(OpenRouterTransport),
    Vercel(VercelTransport),
}

impl Provider {
    pub fn from_config(config: &ProviderConfig) -> Result<Self> {
        match config {
            ProviderConfig::OpenAI {
                auth,
                model,
                base_url,
            } => Ok(Self::OpenAI(OpenAICodexTransport::new(
                model.clone(),
                auth.clone(),
                base_url.clone(),
            ))),
            ProviderConfig::Anthropic {
                auth,
                model,
                base_url,
            } => Ok(Self::Claude(AnthropicTransport::new(
                model.clone(),
                auth.clone(),
                base_url.clone(),
            ))),
            ProviderConfig::OpenRouter {
                model,
                api_key,
                base_url,
            } => Ok(Self::OpenRouter(OpenRouterTransport::new(
                model.clone(),
                api_key.clone(),
                base_url.clone(),
            ))),
            ProviderConfig::Vercel {
                model,
                api_key,
                base_url,
            } => Ok(Self::Vercel(VercelTransport::new(
                model.clone(),
                api_key.clone(),
                base_url.clone(),
            ))),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::OpenAI(_) => "openai",
            Self::Claude(_) => "anthropic",
            Self::OpenRouter(_) => "openrouter",
            Self::Vercel(_) => "vercel",
        }
    }

    pub fn model(&self) -> &str {
        match self {
            Self::OpenAI(t) => &t.model,
            Self::Claude(t) => &t.model,
            Self::OpenRouter(t) => t.model(),
            Self::Vercel(t) => t.model(),
        }
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        match self {
            Self::OpenAI(t) => t.stream_chat(request).await,
            Self::Claude(t) => t.stream_chat(request).await,
            Self::OpenRouter(t) => t.stream_chat(request).await,
            Self::Vercel(t) => t.stream_chat(request).await,
        }
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        ChatResponse::collect(self.stream_chat(request).await?).await
    }

    /// Returns the provider's prompt-cache and compaction policy (resolved by model for gateways).
    pub fn cache_policy(&self, model: Option<&str>) -> CachePolicy {
        match self {
            Self::OpenAI(t) => t.cache_policy(),
            Self::Claude(t) => t.cache_policy(),
            Self::OpenRouter(t) => t.cache_policy(model),
            Self::Vercel(t) => t.cache_policy(model),
        }
    }

    /// Executes warm-cache conversation compaction using this provider's native strategy.
    pub async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        match self {
            Self::OpenAI(t) => t.compact(request).await,
            Self::Claude(t) => t.compact(request).await,
            Self::OpenRouter(t) => t.compact(request).await,
            Self::Vercel(t) => t.compact(request).await,
        }
    }

    /// Lists available models from the provider's curated catalog or live `/models` endpoint.
    pub async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        match self {
            Self::OpenAI(_) => Ok(catalog::static_models(ProviderKind::OpenAI)),
            Self::Claude(_) => Ok(catalog::static_models(ProviderKind::Anthropic)),
            Self::OpenRouter(t) => t.list_models().await,
            Self::Vercel(t) => t.list_models().await,
        }
    }
}

#[async_trait]
impl ModelClient for Provider {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.stream_chat(request).await
    }

    fn cache_policy(&self, model: Option<&str>) -> CachePolicy {
        Provider::cache_policy(self, model)
    }

    async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        Provider::compact(self, request).await
    }
}
