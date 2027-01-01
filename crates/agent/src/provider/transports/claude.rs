//! Anthropic Messages API SSE transport supporting both API keys and Claude OAuth.
use std::{collections::BTreeMap, ops::ControlFlow};

use reqwest::{Client, RequestBuilder};
use rushdino_common::{
    ProviderFailure, Result,
    models::{Message, Role, ToolCall},
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    constants::{
        ANTHROPIC_API_VERSION as ANTHROPIC_VERSION, ANTHROPIC_DEFAULT_BASE_URL as DEFAULT_BASE_URL,
        ANTHROPIC_DEFAULT_MAX_TOKENS as DEFAULT_MAX_TOKENS,
        ANTHROPIC_THINKING_REPLY_HEADROOM as THINKING_REPLY_HEADROOM, CLAUDE_CLI_USER_AGENT,
        CLAUDE_CODE_IDENTITY,
    },
    provider::{
        cache::{CachePolicy, CompactRequest, CompactResponse},
        sse::{SseEvent, drive_sse_stream, http_client, spawn_stream},
        types::{AnthropicAuth, ChatChunk, ChatRequest, ChatResponse, Usage},
    },
};

#[derive(Clone)]
pub struct AnthropicTransport {
    client: Client,
    pub model: String,
    auth: AnthropicAuth,
    base_url: Option<String>,
}

impl AnthropicTransport {
    pub fn new(model: String, auth: AnthropicAuth, base_url: Option<String>) -> Self {
        Self {
            client: http_client(),
            model: model.trim().to_owned(),
            auth,
            base_url: base_url
                .map(|u| u.trim().trim_end_matches('/').to_owned())
                .filter(|u| !u.is_empty()),
        }
    }

    pub fn is_oauth(&self) -> bool {
        !matches!(self.auth, AnthropicAuth::ApiKey { .. })
    }

    pub fn endpoint(&self) -> String {
        let base = self.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL);
        if self.is_oauth() {
            format!("{base}/v1/messages?beta=true")
        } else {
            format!("{base}/v1/messages")
        }
    }

    async fn authenticate(&self, req: RequestBuilder) -> Result<RequestBuilder> {
        Ok(match &self.auth {
            AnthropicAuth::ApiKey { api_key } => req.header("x-api-key", api_key.trim()),
            AnthropicAuth::OAuth { .. } | AnthropicAuth::OAuthProfile { .. } => req
                .bearer_auth(self.auth.oauth_token().await?)
                .header("anthropic-beta", "claude-code-20250219,oauth-2025-04-20")
                .header("user-agent", CLAUDE_CLI_USER_AGENT)
                .header("accept", "application/json")
                .header("anthropic-dangerous-direct-browser-access", "true")
                .header("x-app", "cli"),
        })
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let model = request.model.clone().unwrap_or_else(|| self.model.clone());
        let body = build_request_body(&request, &model, self.is_oauth());
        let req = self
            .authenticate(self.client.post(self.endpoint()))
            .await?
            .header("anthropic-version", ANTHROPIC_VERSION)
            .json(&body);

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
        CachePolicy::anthropic()
    }

    pub async fn compact(&self, request: CompactRequest) -> Result<CompactResponse> {
        let chat_req = request.to_chat(self.cache_policy());
        let response = ChatResponse::collect(self.stream_chat(chat_req).await?).await?;
        Ok(CompactResponse::from(response))
    }
}

/// Builds an Anthropic Messages API streaming request body from [`ChatRequest`].
pub fn build_request_body(request: &ChatRequest, model: &str, is_oauth: bool) -> Value {
    let mut system_blocks = Vec::new();
    if is_oauth {
        system_blocks.push(json!({ "type": "text", "text": CLAUDE_CODE_IDENTITY }));
    }
    let system_text: String = request
        .messages
        .iter()
        .filter(|m| m.role == Role::System)
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if !system_text.trim().is_empty() {
        system_blocks.push(json!({
            "type": "text",
            "text": system_text,
            "cache_control": { "type": "ephemeral" },
        }));
    }

    let has_tools = request.tools.as_deref().is_some_and(|t| !t.is_empty());
    let pre_breakpoints = usize::from(!system_blocks.is_empty()) + usize::from(has_tools);
    let max_msg_breakpoints = 4usize.saturating_sub(pre_breakpoints);
    let messages = convert_messages(&request.messages, max_msg_breakpoints);
    let thinking_budget = request
        .thinking_level
        .as_ref()
        .and_then(|t| t.anthropic_budget_tokens());
    let max_tokens = match (request.max_tokens, thinking_budget) {
        (Some(m), _) => m,
        (None, Some(budget)) => DEFAULT_MAX_TOKENS.max(budget + THINKING_REPLY_HEADROOM),
        (None, None) => DEFAULT_MAX_TOKENS,
    };
    let mut body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "messages": messages,
        "stream": true,
    });
    if !system_blocks.is_empty() {
        body["system"] = json!(system_blocks);
    }

    if let Some(budget) = thinking_budget {
        if max_tokens > budget {
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
        }
    } else if let Some(temp) = request.temperature {
        body["temperature"] = json!(temp);
    }

    if let Some(tools) = request.tools.as_deref().filter(|t| !t.is_empty()) {
        let mut defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                })
            })
            .collect();
        if let Some(last) = defs.last_mut() {
            last["cache_control"] = json!({ "type": "ephemeral" });
        }
        body["tools"] = json!(defs);
        if request.tools_off {
            body["tool_choice"] = json!({ "type": "none" });
        }
    }

    body
}

fn convert_messages(messages: &[Message], max_breakpoints: usize) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut idx = 0;

    while idx < messages.len() {
        let msg = &messages[idx];
        match msg.role {
            Role::System => {
                idx += 1;
            }
            Role::User => {
                let mut block = json!({ "type": "text", "text": msg.content });
                if msg.cache_breakpoint == Some(true) {
                    block["cache_control"] = json!({ "type": "ephemeral" });
                }
                out.push(json!({ "role": "user", "content": [block] }));
                idx += 1;
            }
            Role::Assistant => {
                let content = if let Some(blocks) =
                    msg.anthropic_content.as_ref().filter(|b| !b.is_empty())
                {
                    json!(blocks)
                } else {
                    let mut blocks = Vec::new();
                    if !msg.content.is_empty() {
                        blocks.push(json!({ "type": "text", "text": msg.content }));
                    }
                    if let Some(calls) = &msg.tool_calls {
                        for call in calls {
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": call.id,
                                "name": call.name,
                                "input": call.arguments,
                            }));
                        }
                    }
                    json!(blocks)
                };
                out.push(json!({ "role": "assistant", "content": content }));
                idx += 1;
            }
            Role::Tool => {
                let mut tool_blocks = Vec::new();
                while idx < messages.len() && messages[idx].role == Role::Tool {
                    let tool_msg = &messages[idx];
                    let mut block = json!({
                        "type": "tool_result",
                        "tool_use_id": tool_msg.id,
                        "content": tool_msg.content,
                    });
                    if tool_msg.cache_breakpoint == Some(true) {
                        block["cache_control"] = json!({ "type": "ephemeral" });
                    }
                    tool_blocks.push(block);
                    idx += 1;
                }
                out.push(json!({ "role": "user", "content": tool_blocks }));
            }
        }
    }
    cap_message_cache_controls(&mut out, max_breakpoints);
    out
}

/// Keeps only the latest `max_breakpoints` `cache_control` markers in `messages` so total
/// request breakpoints (`tools` + `system` + `messages`) never exceed Anthropic's limit of 4.
fn cap_message_cache_controls(messages: &mut [Value], max_breakpoints: usize) {
    let mut positions = Vec::new();
    for (mi, msg) in messages.iter().enumerate() {
        if let Some(blocks) = msg.get("content").and_then(Value::as_array) {
            for (bi, block) in blocks.iter().enumerate() {
                if block.get("cache_control").is_some() {
                    positions.push((mi, bi));
                }
            }
        }
    }
    if positions.len() <= max_breakpoints {
        return;
    }
    let to_strip = positions.len() - max_breakpoints;
    for (mi, bi) in positions.into_iter().take(to_strip) {
        if let Some(obj) = messages[mi]
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .and_then(|arr| arr.get_mut(bi))
            .and_then(Value::as_object_mut)
        {
            obj.remove("cache_control");
        }
    }
}

struct PendingBlock {
    kind: String,
    id: String,
    name: String,
    text: String,
    input_json: String,
    signature: Option<String>,
}

/// Stateful incremental parser for Anthropic Messages SSE frames.
#[derive(Default)]
pub struct StreamState {
    blocks: BTreeMap<usize, PendingBlock>,
    usage: Usage,
    finish_reason: Option<String>,
}

impl StreamState {
    pub fn handle_event(&mut self, event: &SseEvent) -> ControlFlow<ChatChunk, Vec<ChatChunk>> {
        let payload: Value = match serde_json::from_str(event.data.trim()) {
            Ok(v) => v,
            Err(_) => return ControlFlow::Continue(Vec::new()),
        };
        let kind = event
            .event
            .as_deref()
            .or_else(|| payload.get("type").and_then(Value::as_str))
            .unwrap_or("");

        match kind {
            "error" => {
                let msg = payload
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("anthropic stream error");
                ControlFlow::Break(ChatChunk::failed(ProviderFailure::stream(msg)))
            }
            "message_start" => {
                if let Some(usage) = payload.get("message").and_then(|m| m.get("usage")) {
                    self.usage.prompt_tokens = usage
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as u32;
                    self.usage.cache_read_tokens = usage
                        .get("cache_read_input_tokens")
                        .and_then(Value::as_u64)
                        .map(|n| n as u32);
                    self.usage.cache_write_tokens = usage
                        .get("cache_creation_input_tokens")
                        .and_then(Value::as_u64)
                        .map(|n| n as u32);
                }
                ControlFlow::Continue(Vec::new())
            }
            "content_block_start" => {
                let idx = payload.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(block) = payload.get("content_block") {
                    let btype = block
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    self.blocks.insert(
                        idx,
                        PendingBlock {
                            kind: btype,
                            id,
                            name,
                            text: String::new(),
                            input_json: String::new(),
                            signature: None,
                        },
                    );
                }
                ControlFlow::Continue(Vec::new())
            }
            "content_block_delta" => {
                let idx = payload.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let Some(delta) = payload.get("delta") else {
                    return ControlFlow::Continue(Vec::new());
                };
                let delta_type = delta.get("type").and_then(Value::as_str).unwrap_or("");
                let mut chunks = Vec::new();
                if let Some(entry) = self.blocks.get_mut(&idx) {
                    match delta_type {
                        "text_delta" => {
                            if let Some(text) = delta.get("text").and_then(Value::as_str) {
                                entry.text.push_str(text);
                                if !text.is_empty() {
                                    chunks.push(ChatChunk::text(text));
                                }
                            }
                        }
                        "thinking_delta" => {
                            if let Some(thinking) = delta.get("thinking").and_then(Value::as_str) {
                                entry.text.push_str(thinking);
                                if !thinking.is_empty() {
                                    chunks.push(ChatChunk::thinking(thinking));
                                }
                            }
                        }
                        "signature_delta" => {
                            if let Some(sig) = delta.get("signature").and_then(Value::as_str) {
                                entry.signature.get_or_insert_default().push_str(sig);
                            }
                        }
                        "input_json_delta" => {
                            if let Some(part) = delta.get("partial_json").and_then(Value::as_str) {
                                entry.input_json.push_str(part);
                            }
                        }
                        _ => {}
                    }
                }
                ControlFlow::Continue(chunks)
            }
            "message_delta" => {
                if let Some(reason) = payload
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    self.finish_reason = Some(reason.to_owned());
                }
                if let Some(out_tokens) = payload
                    .get("usage")
                    .and_then(|u| u.get("output_tokens"))
                    .and_then(Value::as_u64)
                {
                    self.usage.completion_tokens = out_tokens as u32;
                }
                ControlFlow::Continue(Vec::new())
            }
            "message_stop" => ControlFlow::Break(self.finalize()),
            _ => ControlFlow::Continue(Vec::new()),
        }
    }

    fn finalize(&mut self) -> ChatChunk {
        let mut tool_calls = Vec::new();
        let mut blocks_out = Vec::new();

        for block in std::mem::take(&mut self.blocks).into_values() {
            match block.kind.as_str() {
                "text" => {
                    blocks_out.push(json!({ "type": "text", "text": block.text }));
                }
                "thinking" => {
                    let mut obj = json!({ "type": "thinking", "thinking": block.text });
                    if let Some(sig) = block.signature {
                        obj["signature"] = json!(sig);
                    }
                    blocks_out.push(obj);
                }
                "tool_use" => {
                    let input: Value =
                        serde_json::from_str(&block.input_json).unwrap_or_else(|_| json!({}));
                    blocks_out.push(json!({
                        "type": "tool_use",
                        "id": block.id,
                        "name": block.name,
                        "input": input,
                    }));
                    tool_calls.push(ToolCall {
                        id: block.id,
                        name: block.name,
                        arguments: input,
                    });
                }
                _ => {}
            }
        }

        // Normalize `prompt_tokens` to total input tokens (uncached + cache_read + cache_write)
        // so token totals and `cache_hit_rate()` match OpenAI/OpenRouter semantics uniformly.
        let total_input = self
            .usage
            .prompt_tokens
            .saturating_add(self.usage.cache_read_tokens.unwrap_or(0))
            .saturating_add(self.usage.cache_write_tokens.unwrap_or(0));
        self.usage.prompt_tokens = total_input;
        let total = total_input.saturating_add(self.usage.completion_tokens);
        self.usage.total_tokens = total;
        self.usage.context_tokens = Some(total);

        ChatChunk {
            tool_calls,
            finish_reason: self.finish_reason.take(),
            usage: Some(std::mem::take(&mut self.usage)),
            anthropic_content: (!blocks_out.is_empty()).then_some(blocks_out),
            ..ChatChunk::end()
        }
    }
}
