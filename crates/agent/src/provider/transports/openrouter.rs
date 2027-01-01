//! OpenRouter HTTP API-key transport (`https://openrouter.ai/api/v1`).
use rushdino_common::Result;
use tokio::sync::mpsc;

use crate::provider::{
    cache::{CachePolicy, CompactRequest, CompactResponse},
    types::{ChatChunk, ChatRequest, ModelInfo},
};

use super::chat_completions::ChatCompletionsClient;

pub use crate::constants::OPENROUTER_BASE_URL as BASE_URL;

#[derive(Clone)]
pub struct OpenRouterTransport(ChatCompletionsClient);

impl OpenRouterTransport {
    pub fn new(model: String, api_key: String, base_url: Option<String>) -> Self {
        Self(ChatCompletionsClient::new(
            BASE_URL, model, api_key, base_url,
        ))
    }

    pub fn base_url(&self) -> &str {
        &self.0.base_url
    }

    pub fn model(&self) -> &str {
        &self.0.model
    }

    pub async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        self.0.list_models().await
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.0.stream_chat(request).await
    }

    pub fn cache_policy(&self, model: Option<&str>) -> CachePolicy {
        self.0.cache_policy(model)
    }

    pub async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        self.0.compact(request).await
    }
}
