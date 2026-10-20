//! OpenAI Chat Completions streaming provider.
//!
//! Translated from `openai_completions.ts`.  Implements the `/chat/completions`
//! endpoint with streaming support, compat detection (Mistral, Grok, Groq, Z.ai,
//! OpenRouter, etc.) and reasoning/thinking block handling.

use std::collections::HashMap;

use reqwest::Client;
use serde_json::Value;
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

/// Thinking/reasoning format used by an endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingFormat {
    OpenAI,
    Zai,
    Qwen,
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
    pub supports_usage_in_streaming: bool,
    pub max_tokens_field: MaxTokensField,
    pub requires_assistant_after_tool_result: bool,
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
    pub api_key: Option<String>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
    pub reasoning_effort: Option<String>, // "minimal"|"low"|"medium"|"high"|"xhigh"
    pub tool_choice: Option<Value>,
    pub extra_headers: HashMap<String, String>,
    pub session_id: Option<String>,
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
            client: Client::new(),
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
            supports_usage_in_streaming: true,
            max_tokens_field: if use_max_tokens {
                MaxTokensField::MaxTokens
            } else {
                MaxTokensField::MaxCompletionTokens
            },
            requires_assistant_after_tool_result: false,
            requires_mistral_tool_ids: is_mistral,
            thinking_format: if is_zai || is_mistral {
                // Zai and Qwen-style
                if is_zai {
                    ThinkingFormat::Zai
                } else {
                    ThinkingFormat::OpenAI
                }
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
        let stream_opts = CompletionsStreamOptions {
            reasoning_effort,
            ..Default::default()
        };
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
        let api_key = stream_opts
            .api_key
            .clone()
            .or_else(|| self.api_key.clone())
            .unwrap_or_default();

        let body = request_body(request, model_id, &compat, &provider, &stream_opts);

        let client = self.client.clone();
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let mut headers = reqwest::header::HeaderMap::new();

        for (k, v) in &stream_opts.extra_headers {
            if let (Ok(name), Ok(val)) = (
                reqwest::header::HeaderName::from_bytes(k.as_bytes()),
                reqwest::header::HeaderValue::from_str(v),
            ) {
                headers.insert(name, val);
            }
        }

        let call_start = std::time::Instant::now();
        crate::spawn_stream(tx.clone(), async move {
            let mut req = client
                .post(&url)
                .headers(headers)
                .json(&body)
                .timeout(std::time::Duration::from_secs(300));

            if !api_key.is_empty() {
                req = req.bearer_auth(&api_key);
            }

            let response = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx
                        .send(ChatChunk::failed(
                            rushdino_common::ProviderFailure::request(
                                &e,
                                std::time::Duration::from_secs(300),
                            ),
                        ))
                        .await;
                    return;
                }
            };

            if !response.status().is_success() {
                let status = response.status();
                let body_text = response.text().await.unwrap_or_default();
                let _ = tx
                    .send(ChatChunk::failed(rushdino_common::ProviderFailure::http(
                        status, &body_text,
                    )))
                    .await;
                return;
            }

            process_completions_stream(response, tx, call_start).await;
        });

        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ToolDefinition;
    use rushdino_common::models::{Message, Role};
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Spawn a minimal HTTP/SSE mock server on a random port.
    /// Returns the base URL (e.g. "http://127.0.0.1:PORT").
    async fn spawn_sse_server(sse_body: String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let _ = stream.read(&mut buf).await;
            let content_length = sse_body.len();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {content_length}\r\nConnection: close\r\n\r\n{sse_body}"
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });
        format!("http://127.0.0.1:{port}")
    }

    fn user_message(content: &str) -> Message {
        Message::new(String::new(), Role::User, content)
    }

    fn simple_request(content: &str) -> ChatRequest {
        ChatRequest {
            messages: vec![user_message(content)],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: None,
            prompt_cache_key: None,
            system_layers: None,
        }
    }

    #[tokio::test]
    async fn stream_chat_captures_usage_from_sse_usage_event() {
        let sse_body = concat!(
            "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\n",
            "data: [DONE]\n\n",
        ).to_owned();

        let base_url = spawn_sse_server(sse_body).await;
        let provider = CompletionsProvider::new(base_url, "gpt-4o".to_owned(), None, None);

        let response = provider.chat(simple_request("Hello")).await.unwrap();

        assert_eq!(response.content, "Hi");
        let usage = response
            .usage
            .expect("usage must be populated when provided in SSE stream");
        assert_eq!(usage.prompt_tokens, 10);
        assert_eq!(usage.completion_tokens, 5);
        assert_eq!(usage.total_tokens, 15);
    }

    #[test]
    fn action_variant_tool_schemas_use_non_strict_conversion() {
        let tool = ToolDefinition {
            name: "agent_team".into(),
            description: "Manage teammates".into(),
            parameters: json!({"type":"object","properties":{"action":{"type":"string"}},"oneOf":[{"required":["action"]}]}),
        };
        let compat = CompletionsProvider::new(
            "https://api.openai.com/v1".into(),
            "gpt-4o".into(),
            None,
            None,
        )
        .detect_compat();
        let converted =
            crate::openai::completions_body::convert_tools(std::slice::from_ref(&tool), &compat);
        assert_eq!(converted[0]["function"]["strict"], false);
        assert_eq!(converted[0]["function"]["parameters"], tool.parameters);
    }
}
