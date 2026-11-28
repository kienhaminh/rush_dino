use std::collections::HashSet;

use reqwest::Client;
use serde_json::json;
use tokio::sync::mpsc;

use rushdino_common::Result;

use crate::types::{ChatChunk, ChatRequest, ChatResponse};

use super::responses_shared::{
    convert_responses_messages, convert_responses_tools, process_responses_stream,
    ConvertResponsesMessagesOptions,
};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Providers that use the pipe-separated `{call_id}|{item_id}` format for
/// tool call IDs in the Responses API.
fn openai_tool_call_providers() -> HashSet<String> {
    ["openai", "openai-codex", "opencode"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn set_temperature(
    body: &mut serde_json::Value,
    temperature: Option<f32>,
    provider: &str,
    base_url: &str,
    model: &str,
) {
    let base_url = base_url.trim().trim_end_matches('/');
    let base_url = match base_url.rsplit_once('/') {
        Some((base, endpoint)) if endpoint.eq_ignore_ascii_case("responses") => base,
        _ => base_url,
    };
    if let Some(temp) = temperature.filter(|_| {
        !(provider == "openai"
            && crate::is_official_openai_base_url(Some(base_url))
            && model.starts_with("gpt-6"))
    }) {
        body["temperature"] = json!(temp);
    }
}

// ---------------------------------------------------------------------------
// Stream options
// ---------------------------------------------------------------------------

/// Options for OpenAI Responses-API streaming calls.
#[derive(Debug, Clone, Default)]
pub struct ResponsesStreamOptions {
    pub reasoning_effort: Option<String>, // "minimal"|"low"|"medium"|"high"|"xhigh"
}

// ---------------------------------------------------------------------------
// Provider struct
// ---------------------------------------------------------------------------

/// Streaming provider for the OpenAI Responses API (`/responses`).
///
/// Mirrors `streamOpenAIResponses` / `createClient` / `buildParams` from
/// `openai_ressponse.ts`.
#[derive(Clone)]
pub struct ResponsesProvider {
    client: Client,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    /// Optional provider hint for compat detection (e.g. "openai", "github-copilot").
    pub provider_hint: Option<String>,
    /// Whether the model is a reasoning model (influences system/developer role selection).
    pub is_reasoning_model: bool,
}

impl ResponsesProvider {
    pub fn new(
        base_url: String,
        model: String,
        api_key: Option<String>,
        provider_hint: Option<String>,
        is_reasoning_model: bool,
    ) -> Self {
        Self {
            client: crate::http::client(),
            base_url: base_url.trim().to_owned(),
            model: model.trim().to_owned(),
            api_key: api_key.map(|k| k.trim().to_owned()),
            provider_hint,
            is_reasoning_model,
        }
    }

    // -----------------------------------------------------------------------
    // URL helpers
    // -----------------------------------------------------------------------

    fn responses_url(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        if base.ends_with("/responses") {
            base.to_owned()
        } else {
            format!("{}/responses", base)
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
        let stream_opts = ResponsesStreamOptions { reasoning_effort };
        let rx = self.stream_chat(request, stream_opts).await?;
        ChatResponse::collect(rx).await
    }

    pub async fn stream_chat(
        &self,
        request: ChatRequest,
        stream_opts: ResponsesStreamOptions,
    ) -> Result<mpsc::Receiver<ChatChunk>> {
        let (tx, rx) = mpsc::channel(128);

        let provider = self.provider_hint.clone().unwrap_or_default();
        let allowed_providers = openai_tool_call_providers();
        let model_id = request.model.clone().unwrap_or_else(|| self.model.clone());
        let api_key = self.api_key.clone().unwrap_or_default();

        // Extract system prompt from system_layers or messages
        let system_prompt: Option<String> = request
            .system_layers
            .as_ref()
            .map(|layers| layers.join("\n\n"))
            .or_else(|| {
                request
                    .messages
                    .iter()
                    .find(|m| m.role == rushdino_common::models::Role::System)
                    .map(|m| m.content.clone())
            });

        // Filter out system messages — they're handled via the prompt header
        let conversation: Vec<rushdino_common::models::Message> = request
            .messages
            .into_iter()
            .filter(|m| m.role != rushdino_common::models::Role::System)
            .collect();

        // Convert messages
        let opts = ConvertResponsesMessagesOptions {
            include_system_prompt: true,
        };
        let messages = convert_responses_messages(
            &conversation,
            system_prompt.as_deref(),
            self.is_reasoning_model,
            &allowed_providers,
            &provider,
            &opts,
        );

        // Guard: OpenAI Responses API rejects empty `input` arrays with
        // "missing_required_parameter". Ensure at least one user input exists.
        let messages = if messages.is_empty() {
            vec![json!({
                "role": "user",
                "content": [{ "type": "input_text", "text": "Continue." }]
            })]
        } else {
            messages
        };

        // Build request body
        let mut body = json!({
            "model": model_id,
            "input": messages,
            "stream": true,
            "store": false,
        });

        // Prompt cache key (session affinity)
        if let Some(sid) = request.prompt_cache_key {
            body["prompt_cache_key"] = json!(sid);
        }

        // Max output tokens
        if let Some(max_tok) = request.max_tokens {
            body["max_output_tokens"] = json!(max_tok);
        }

        // Temperature
        set_temperature(
            &mut body,
            request.temperature,
            &provider,
            &self.base_url,
            &model_id,
        );

        // Tools
        if let Some(tools) = &request.tools {
            body["tools"] = json!(convert_responses_tools(tools, None));
        }

        // Reasoning
        if self.is_reasoning_model {
            if let Some(effort) = stream_opts.reasoning_effort {
                body["reasoning"] = json!({
                    "effort": effort,
                    "summary": "auto"
                });
                body["include"] = json!(["reasoning.encrypted_content"]);
            }
        }

        let client = self.client.clone();
        let url = self.responses_url();

        let call_start = tokio::time::Instant::now();
        crate::spawn_stream(tx.clone(), async move {
            let mut req = client
                .post(&url)
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .json(&body);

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

            // Delegate to shared stream processor
            process_responses_stream(response, tx, call_start).await;
        });

        Ok(rx)
    }
}

#[cfg(test)]
#[path = "responses_temperature_tests.rs"]
mod temperature_tests;

#[cfg(test)]
#[path = "responses_tests.rs"]
mod tests;
