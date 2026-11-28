//! OpenAI Chat Completions streaming provider.
//!
//! Translated from `openai_completions.ts`.  Implements the `/chat/completions`
//! endpoint with streaming support, compat detection (Mistral, Grok, Groq, Z.ai,
//! OpenRouter, etc.) and reasoning/thinking block handling.

use std::collections::HashMap;

use reqwest::Client;
use tokio::sync::mpsc;

use rushdino_common::Result;

use super::{completions_body::request_body, completions_stream::process_completions_stream};
use crate::types::{ChatChunk, ChatRequest, ChatResponse};

// ---------------------------------------------------------------------------
// Compat settings
// ---------------------------------------------------------------------------

/// Which field to use for the maximum number of output tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaxTokensField {
    MaxTokens,
    MaxCompletionTokens,
}

#[cfg(test)]
#[path = "completions_finish_tests.rs"]
mod finish_tests;

/// Thinking/reasoning format used by an endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingFormat {
    OpenAI,
    Zai,
}

/// Resolved compatibility options for a specific provider / base-URL combination.
/// Mirrors `Required<OpenAICompletionsCompat>` from the TypeScript source.
#[derive(Debug, Clone)]
pub struct OpenAICompletionsCompat {
    pub supports_store: bool,
    pub supports_developer_role: bool,
    pub supports_reasoning_effort: bool,
    /// Maps our effort levels ("minimal"…"xhigh") to provider-specific strings.
    pub reasoning_effort_map: HashMap<String, String>,
    pub max_tokens_field: MaxTokensField,
    pub requires_mistral_tool_ids: bool,
    pub thinking_format: ThinkingFormat,
    pub supports_strict_mode: bool,
}

// ---------------------------------------------------------------------------
// Provider struct
// ---------------------------------------------------------------------------

/// Options for a completions streaming call.
#[derive(Debug, Clone, Default)]
pub struct CompletionsStreamOptions {
    pub reasoning_effort: Option<String>, // "minimal"|"low"|"medium"|"high"|"xhigh"
}

/// Streaming provider for the OpenAI `/chat/completions` endpoint.
///
/// Workflows with any OpenAI-compatible backend (Mistral, Grok, Groq, OpenRouter,
/// Vercel AI Gateway, Z.ai, etc.) by auto-detecting compat settings from the
/// configured `base_url` / `provider` hint.
#[derive(Clone)]
pub struct CompletionsProvider {
    client: Client,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    /// Optional provider hint for compat detection (e.g. "mistral", "xai", "groq").
    pub provider_hint: Option<String>,
}

impl CompletionsProvider {
    pub fn new(
        base_url: String,
        model: String,
        api_key: Option<String>,
        provider_hint: Option<String>,
    ) -> Self {
        Self {
            client: crate::http::client(),
            base_url: base_url.trim().to_owned(),
            model: model.trim().to_owned(),
            api_key: api_key.map(|k| k.trim().to_owned()),
            provider_hint,
        }
    }

    // -----------------------------------------------------------------------
    // Compat detection
    // -----------------------------------------------------------------------

    /// Auto-detect compat settings from `provider_hint` and `base_url`.
    /// Mirrors `detectCompat` in the TypeScript source.
    fn detect_compat(&self) -> OpenAICompletionsCompat {
        let provider = self.provider_hint.as_deref().unwrap_or("");
        let base_url = &self.base_url;

        let is_zai = provider == "zai" || base_url.contains("api.z.ai");
        let is_xai = provider == "xai" || base_url.contains("api.x.ai");
        let is_mistral = provider == "mistral" || base_url.contains("mistral.ai");
        let is_groq = provider == "groq" || base_url.contains("groq.com");
        let is_cerebras = provider == "cerebras" || base_url.contains("cerebras.ai");
        let is_opencode = provider == "opencode" || base_url.contains("opencode.ai");
        let is_openrouter = provider == "openrouter" || base_url.contains("openrouter.ai");
        // The gateway forwards to many vendors, so it gets the portable request shape.
        let is_vercel = provider == "vercel" || base_url.contains("ai-gateway.vercel.sh");
        let is_chutes = base_url.contains("chutes.ai");
        let is_deepseek = base_url.contains("deepseek.com");

        let is_non_standard = is_cerebras
            || is_xai
            || is_mistral
            || is_openrouter
            || is_vercel
            || is_chutes
            || is_deepseek
            || is_zai
            || is_opencode;

        let use_max_tokens = is_mistral || is_chutes || is_openrouter || is_vercel;

        // Groq + qwen3-32b maps all effort levels to "default"
        let reasoning_effort_map: HashMap<String, String> =
            if is_groq && self.model == "qwen/qwen3-32b" {
                ["minimal", "low", "medium", "high", "xhigh"]
                    .iter()
                    .map(|&k| (k.to_owned(), "default".to_owned()))
                    .collect()
            } else {
                HashMap::new()
            };

        OpenAICompletionsCompat {
            supports_store: !is_non_standard,
            supports_developer_role: !is_non_standard,
            supports_reasoning_effort: !is_xai && !is_zai,
            reasoning_effort_map,
            max_tokens_field: if use_max_tokens {
                MaxTokensField::MaxTokens
            } else {
                MaxTokensField::MaxCompletionTokens
            },
            requires_mistral_tool_ids: is_mistral,
            thinking_format: if is_zai {
                ThinkingFormat::Zai
            } else {
                ThinkingFormat::OpenAI
            },
            supports_strict_mode: !is_openrouter && !is_vercel,
        }
    }

    // -----------------------------------------------------------------------
    // Public API
    // -----------------------------------------------------------------------

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        let reasoning_effort = request
            .thinking_level
            .as_ref()
            .and_then(|l| l.openai_reasoning_effort())
            .map(str::to_owned);
        let stream_opts = CompletionsStreamOptions { reasoning_effort };
        let rx = self.stream_chat(request, stream_opts).await?;
        ChatResponse::collect(rx).await
    }

    pub async fn stream_chat(
        &self,
        request: ChatRequest,
        stream_opts: CompletionsStreamOptions,
    ) -> Result<mpsc::Receiver<ChatChunk>> {
        let (tx, rx) = mpsc::channel(128);

        let compat = self.detect_compat();
        let provider = self.provider_hint.clone().unwrap_or_default();
        let model_id = request.model.clone().unwrap_or_else(|| self.model.clone());
        let api_key = self.api_key.clone().unwrap_or_default();

        let body = request_body(request, model_id, &compat, &provider, &stream_opts);

        let client = self.client.clone();
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));

        let call_start = tokio::time::Instant::now();
        crate::spawn_stream(tx.clone(), async move {
            let mut req = client.post(&url).json(&body);

            if !api_key.is_empty() {
                req = req.bearer_auth(&api_key);
            }

            let response = match crate::http::send_stream(req, call_start).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(ChatChunk::failed(e)).await;
                    return;
                }
            };

            process_completions_stream(response, tx, call_start).await;
        });

        Ok(rx)
    }
}

#[cfg(test)]
#[path = "completions_tests.rs"]
mod tests;
