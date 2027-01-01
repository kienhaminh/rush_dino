//! OpenAI Codex Responses API SSE transport for ChatGPT OAuth subscriptions.
use std::ops::ControlFlow;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Client;
use rushdino_common::{
    AppError, ProviderFailure, Result,
    models::{Message, Role, ToolCall},
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    constants::{
        OPENAI_CODEX_RESPONSES_URL as CODEX_RESPONSES_URL, OPENAI_JWT_AUTH_CLAIM as JWT_AUTH_CLAIM,
    },
    provider::{
        cache::{CachePolicy, CompactRequest, CompactResponse},
        sse::{SseEvent, drive_sse_stream, http_client, spawn_stream},
        types::{ChatChunk, ChatRequest, ChatResponse, OpenAIAuth, Usage},
    },
};

#[derive(Clone)]
pub struct OpenAICodexTransport {
    client: Client,
    url: String,
    pub model: String,
    auth: OpenAIAuth,
}

impl OpenAICodexTransport {
    pub fn new(model: String, auth: OpenAIAuth, base_url: Option<String>) -> Self {
        let url = base_url
            .map(|u| u.trim().trim_end_matches('/').to_owned())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| CODEX_RESPONSES_URL.to_owned());
        Self {
            client: http_client(),
            url,
            model: model.trim().to_owned(),
            auth,
        }
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let token = self.auth.oauth_token().await?;
        let account_id = extract_account_id(&token)?;
        let model = request.model.clone().unwrap_or_else(|| self.model.clone());
        let cache_key = request.prompt_cache_key.clone();
        let body = build_request_body(&request, &model);

        let mut req = self
            .client
            .post(&self.url)
            .bearer_auth(&token)
            .header("chatgpt-account-id", &account_id)
            .header("OpenAI-Beta", "responses=experimental")
            .header("originator", "pi")
            .header("accept", "text/event-stream")
            .json(&body);
        if let Some(key) = &cache_key {
            req = req.header("session_id", key);
        }

        let (tx, rx) = mpsc::channel(128);
        let mut state = StreamState::default();
        spawn_stream(tx.clone(), async move {
            drive_sse_stream(
                tx,
                req,
                move |event| state.handle_event(&event),
                ChatChunk::end,
            )
            .await;
        });
        Ok(rx)
    }

    pub fn cache_policy(&self) -> CachePolicy {
        CachePolicy::openai()
    }

    pub async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        let chat_req = request.to_chat(self.cache_policy());
        let response = ChatResponse::collect(self.stream_chat(chat_req).await?).await?;
        Ok(CompactResponse::from(response))
    }
}

/// Extracts `chatgpt_account_id` from a ChatGPT OAuth JWT access token.
pub fn extract_account_id(token: &str) -> Result<String> {
    let mut parts = token.split('.');
    let _header = parts.next();
    let payload_b64 = parts
        .next()
        .ok_or_else(|| AppError::Provider("invalid OAuth JWT format".into()))?;
    if parts.next().is_none() || parts.next().is_some() {
        return Err(AppError::Provider("invalid OAuth JWT format".into()));
    }
    let decoded = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|_| AppError::Provider("failed to decode OAuth JWT payload".into()))?;
    let payload: Value = serde_json::from_slice(&decoded)
        .map_err(|_| AppError::Provider("failed to parse OAuth JWT payload".into()))?;
    payload
        .get(JWT_AUTH_CLAIM)
        .and_then(|v| v.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::Provider("missing chatgpt_account_id claim in OAuth JWT".into()))
}

/// Builds an OpenAI Codex Responses API streaming request body from [`ChatRequest`].
pub fn build_request_body(request: &ChatRequest, model: &str) -> Value {
    let instructions: String = request
        .messages
        .iter()
        .filter(|m| m.role == Role::System)
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");

    let mut input = convert_input_items(&request.messages);
    if input.is_empty() {
        input.push(json!({
            "role": "user",
            "content": [{ "type": "input_text", "text": "Continue." }],
        }));
    }

    let mut body = json!({
        "model": model,
        "store": false,
        "stream": true,
        "instructions": instructions,
        "input": input,
        "text": { "verbosity": "medium" },
        "include": ["reasoning.encrypted_content"],
        "tool_choice": "auto",
        "parallel_tool_calls": true,
    });

    if let Some(tools) = request.tools.as_deref().filter(|t| !t.is_empty()) {
        let defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                })
            })
            .collect();
        body["tools"] = json!(defs);
        if request.tools_off {
            body["tool_choice"] = json!("none");
        }
    }

    if let Some(effort) = request
        .thinking_level
        .as_ref()
        .and_then(|t| t.openai_reasoning_effort())
    {
        body["reasoning"] = json!({ "effort": effort, "summary": "auto" });
    }

    if let Some(key) = &request.prompt_cache_key {
        body["prompt_cache_key"] = json!(key);
    }

    body
}

fn convert_input_items(messages: &[Message]) -> Vec<Value> {
    let mut items = Vec::new();
    for msg in messages {
        match msg.role {
            Role::System => {}
            Role::User => {
                items.push(json!({
                    "role": "user",
                    "content": [{ "type": "input_text", "text": msg.content }],
                }));
            }
            Role::Assistant => {
                if !msg.content.is_empty() {
                    items.push(json!({
                        "role": "assistant",
                        "content": [{ "type": "output_text", "text": msg.content }],
                    }));
                }
                if let Some(calls) = &msg.tool_calls {
                    for call in calls {
                        items.push(json!({
                            "type": "function_call",
                            "call_id": call.id,
                            "name": call.name,
                            "arguments": call.arguments.to_string(),
                        }));
                    }
                }
            }
            Role::Tool => {
                items.push(json!({
                    "type": "function_call_output",
                    "call_id": msg.id,
                    "output": msg.content,
                }));
            }
        }
    }
    items
}

/// Stateful incremental parser for OpenAI Responses API SSE frames.
#[derive(Default)]
pub struct StreamState {
    tool_calls: Vec<ToolCall>,
    usage: Option<Usage>,
}

impl StreamState {
    pub fn handle_event(&mut self, event: &SseEvent) -> ControlFlow<ChatChunk, Vec<ChatChunk>> {
        let data = event.data.trim();
        if data.is_empty() {
            return ControlFlow::Continue(Vec::new());
        }
        if data == "[DONE]" {
            return ControlFlow::Break(self.finalize("stop"));
        }

        let payload: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(_) => return ControlFlow::Continue(Vec::new()),
        };
        let kind = event
            .event
            .as_deref()
            .or_else(|| payload.get("type").and_then(Value::as_str))
            .unwrap_or("");

        match kind {
            "response.output_text.delta" => {
                let text = payload.get("delta").and_then(Value::as_str).unwrap_or("");
                if text.is_empty() {
                    ControlFlow::Continue(Vec::new())
                } else {
                    ControlFlow::Continue(vec![ChatChunk::text(text)])
                }
            }
            "response.reasoning_summary_text.delta" => {
                let delta = payload.get("delta").and_then(Value::as_str).unwrap_or("");
                if delta.is_empty() {
                    ControlFlow::Continue(Vec::new())
                } else {
                    ControlFlow::Continue(vec![ChatChunk::thinking(delta)])
                }
            }
            "response.output_item.done" => {
                if let Some(item) = payload.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let id = item
                        .get("call_id")
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let raw_args = item
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("{}");
                    let arguments = serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));
                    if !name.is_empty() {
                        self.tool_calls.push(ToolCall {
                            id,
                            name,
                            arguments,
                        });
                    }
                }
                ControlFlow::Continue(Vec::new())
            }
            "response.completed" | "response.incomplete" => {
                if let Some(usage) = payload
                    .get("response")
                    .and_then(|r| r.get("usage"))
                    .and_then(parse_usage)
                {
                    self.usage = Some(usage);
                }
                let reason = if !self.tool_calls.is_empty() {
                    "tool_calls"
                } else if kind == "response.incomplete" {
                    "length"
                } else {
                    "stop"
                };
                ControlFlow::Break(self.finalize(reason))
            }
            "response.failed" | "error" => {
                let msg = payload
                    .get("response")
                    .and_then(|r| r.get("error"))
                    .and_then(|e| e.get("message"))
                    .or_else(|| payload.get("error").and_then(|e| e.get("message")))
                    .or_else(|| payload.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("openai codex stream failed");
                ControlFlow::Break(ChatChunk::failed(ProviderFailure::stream(msg)))
            }
            _ => ControlFlow::Continue(Vec::new()),
        }
    }

    fn finalize(&mut self, finish_reason: &str) -> ChatChunk {
        ChatChunk {
            tool_calls: std::mem::take(&mut self.tool_calls),
            finish_reason: Some(finish_reason.to_owned()),
            usage: self.usage.take(),
            ..ChatChunk::end()
        }
    }
}

fn parse_usage(value: &Value) -> Option<Usage> {
    let input = value.get("input_tokens")?.as_u64()? as u32;
    let output = value
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let total = value
        .get("total_tokens")
        .and_then(Value::as_u64)
        .map(|n| n as u32)
        .unwrap_or(input.saturating_add(output));
    let cached = value
        .get("input_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    Some(Usage {
        prompt_tokens: input,
        completion_tokens: output,
        total_tokens: total,
        cache_read_tokens: cached,
        cache_write_tokens: None,
        context_tokens: Some(total),
    })
}
