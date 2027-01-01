//! Shared OpenAI Chat Completions HTTP/SSE codec reused by OpenRouter and Vercel transports.
use std::{collections::BTreeMap, ops::ControlFlow};

use reqwest::Client;
use rushdino_common::{
    ProviderFailure, Result,
    models::{Message, Role, ToolCall},
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::provider::{
    cache::{CachePolicy, CompactRequest, CompactResponse},
    catalog::fetch_openai,
    sse::{SseEvent, drive_sse_stream, http_client, spawn_stream},
    types::{ChatChunk, ChatRequest, ChatResponse, ModelInfo, Usage},
};

/// Shared HTTP client for OpenAI-compatible API-key gateways (OpenRouter, Vercel AI Gateway).
#[derive(Clone)]
pub(crate) struct ChatCompletionsClient {
    client: Client,
    pub base_url: String,
    pub model: String,
    api_key: String,
}

impl ChatCompletionsClient {
    pub(crate) fn new(
        default_base_url: &str,
        model: String,
        api_key: String,
        base_url: Option<String>,
    ) -> Self {
        let base_url = base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_base_url)
            .trim_end_matches('/')
            .to_owned();
        Self {
            client: http_client(),
            base_url,
            model: model.trim().to_owned(),
            api_key: api_key.trim().to_owned(),
        }
    }

    pub(crate) async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        fetch_openai(&self.client, &self.base_url, Some(&self.api_key)).await
    }

    pub(crate) async fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> Result<mpsc::Receiver<ChatChunk>> {
        let model = request.model.clone().unwrap_or_else(|| self.model.clone());
        let body = build_request_body(&request, &model);
        let url = format!("{}/chat/completions", self.base_url);
        let mut req = self.client.post(&url).json(&body);
        if !self.api_key.is_empty() {
            req = req.bearer_auth(&self.api_key);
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

    pub(crate) fn cache_policy(&self, model: Option<&str>) -> CachePolicy {
        CachePolicy::gateway_for_model(model.unwrap_or(&self.model))
    }

    pub(crate) async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        let policy = self.cache_policy(request.model.as_deref());
        let chat_req = request.to_chat(policy);
        let response = ChatResponse::collect(self.stream_chat(chat_req).await?).await?;
        Ok(CompactResponse::from(response))
    }
}

/// Builds an OpenAI Chat Completions streaming request body from [`ChatRequest`].
pub fn build_request_body(request: &ChatRequest, model: &str) -> Value {
    let policy = CachePolicy::gateway_for_model(model);
    let pass_cache_control = policy.explicit_breakpoints;
    let keep_user_indices = if pass_cache_control {
        let mut marked: Vec<usize> = request
            .messages
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                (m.role == Role::User && m.cache_breakpoint == Some(true)).then_some(i)
            })
            .collect();
        if marked.len() > 2 {
            marked = marked.split_off(marked.len() - 2);
        }
        marked
    } else {
        Vec::new()
    };
    let messages: Vec<Value> = request
        .messages
        .iter()
        .enumerate()
        .map(|(idx, msg)| {
            let mark = pass_cache_control
                && (msg.role == Role::System || keep_user_indices.contains(&idx));
            convert_message(msg, mark)
        })
        .collect();
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
    });

    if let Some(temp) = request.temperature {
        body["temperature"] = json!(temp);
    }
    if let Some(max_tokens) = request.max_tokens {
        body["max_tokens"] = json!(max_tokens);
    }
    if let Some(effort) = request
        .thinking_level
        .as_ref()
        .and_then(|t| t.openai_reasoning_effort())
    {
        body["reasoning_effort"] = json!(effort);
    }
    if let Some(tools) = request.tools.as_deref().filter(|t| !t.is_empty()) {
        let defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    }
                })
            })
            .collect();
        body["tools"] = json!(defs);
        if request.tools_off {
            body["tool_choice"] = json!("none");
        }
    }
    if policy.supports_cache_key
        && let Some(key) = &request.prompt_cache_key
    {
        body["prompt_cache_key"] = json!(key);
    }
    body
}

fn convert_message(msg: &Message, with_cache_control: bool) -> Value {
    match msg.role {
        Role::System if with_cache_control => json!({
            "role": "system",
            "content": [{
                "type": "text",
                "text": msg.content,
                "cache_control": { "type": "ephemeral" },
            }],
        }),
        Role::System => json!({ "role": "system", "content": msg.content }),
        Role::User if with_cache_control => json!({
            "role": "user",
            "content": [{
                "type": "text",
                "text": msg.content,
                "cache_control": { "type": "ephemeral" },
            }],
        }),
        Role::User => json!({ "role": "user", "content": msg.content }),
        Role::Tool => json!({
            "role": "tool",
            "tool_call_id": msg.id,
            "content": msg.content,
        }),
        Role::Assistant => {
            let mut obj = json!({ "role": "assistant", "content": msg.content });
            if let Some(calls) = msg.tool_calls.as_deref().filter(|c| !c.is_empty()) {
                let encoded: Vec<Value> = calls
                    .iter()
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "type": "function",
                            "function": {
                                "name": c.name,
                                "arguments": c.arguments.to_string(),
                            }
                        })
                    })
                    .collect();
                obj["tool_calls"] = json!(encoded);
            }
            obj
        }
    }
}

#[derive(Default)]
struct PendingToolCall {
    id: String,
    name: String,
    arguments: String,
}

/// Stateful incremental parser for OpenAI-compatible SSE frames.
#[derive(Default)]
pub struct StreamState {
    tool_calls: BTreeMap<usize, PendingToolCall>,
    finish_reason: Option<String>,
    usage: Option<Usage>,
}

impl StreamState {
    pub fn handle_event(&mut self, event: &SseEvent) -> ControlFlow<ChatChunk, Vec<ChatChunk>> {
        let data = event.data.trim();
        if data.is_empty() {
            return ControlFlow::Continue(Vec::new());
        }
        if data == "[DONE]" {
            return ControlFlow::Break(self.finalize());
        }

        let payload: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(_) => return ControlFlow::Continue(Vec::new()),
        };

        if let Some(err) = payload.get("error") {
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("provider stream error");
            return ControlFlow::Break(ChatChunk::failed(ProviderFailure::stream(message)));
        }

        if let Some(usage) = payload.get("usage").and_then(parse_usage) {
            self.usage = Some(usage);
        }

        let mut emitted = Vec::new();
        if let Some(choice) = payload
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
        {
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                self.finish_reason = Some(reason.to_owned());
            }
            if let Some(delta) = choice.get("delta") {
                if let Some(thinking) = delta
                    .get("reasoning")
                    .or_else(|| delta.get("reasoning_content"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    emitted.push(ChatChunk::thinking(thinking));
                }
                if let Some(text) = delta
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    emitted.push(ChatChunk::text(text));
                }
                if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                    for tc in calls {
                        let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        let entry = self.tool_calls.entry(idx).or_default();
                        if let Some(id) = tc.get("id").and_then(Value::as_str) {
                            entry.id.push_str(id);
                        }
                        if let Some(func) = tc.get("function") {
                            if let Some(name) = func.get("name").and_then(Value::as_str) {
                                entry.name.push_str(name);
                            }
                            if let Some(args) = func.get("arguments").and_then(Value::as_str) {
                                entry.arguments.push_str(args);
                            }
                        }
                    }
                }
            }
        }
        ControlFlow::Continue(emitted)
    }

    fn finalize(&mut self) -> ChatChunk {
        let calls: Vec<ToolCall> = std::mem::take(&mut self.tool_calls)
            .into_values()
            .filter(|tc| !tc.name.is_empty())
            .map(|tc| {
                let arguments = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
                ToolCall {
                    id: tc.id,
                    name: tc.name,
                    arguments,
                }
            })
            .collect();
        ChatChunk {
            tool_calls: calls,
            finish_reason: self.finish_reason.take(),
            usage: self.usage.take(),
            ..ChatChunk::end()
        }
    }
}

fn parse_usage(value: &Value) -> Option<Usage> {
    let prompt = value.get("prompt_tokens")?.as_u64()? as u32;
    let completion = value
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let total = value
        .get("total_tokens")
        .and_then(Value::as_u64)
        .map(|n| n as u32)
        .unwrap_or(prompt.saturating_add(completion));
    let cache_read = value
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let cache_write = value
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cache_write_tokens"))
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    Some(Usage {
        prompt_tokens: prompt,
        completion_tokens: completion,
        total_tokens: total,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        context_tokens: Some(total),
    })
}
