use futures::StreamExt;
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use rushdino_common::{models::ToolCall, AppError, ProviderFailure, Result};

use crate::types::{AnthropicAuth, ChatChunk, ChatRequest, ChatResponse, ThinkingLevel, Usage};

#[derive(Clone)]
pub struct AnthropicProvider {
    client: Client,
    pub model: String,
    auth: AnthropicAuth,
    pub base_url: Option<String>,
}

impl AnthropicProvider {
    pub fn new(model: String, auth: AnthropicAuth) -> Self {
        let auth = match auth {
            AnthropicAuth::ApiKey { api_key } => AnthropicAuth::ApiKey {
                api_key: api_key.trim().to_owned(),
            },
            AnthropicAuth::OAuth { access_token } => AnthropicAuth::OAuth {
                access_token: access_token.trim().to_owned(),
            },
        };
        Self {
            client: Client::new(),
            model: model.trim().to_owned(),
            auth,
            base_url: None,
        }
    }

    pub fn with_base_url(mut self, base_url: Option<String>) -> Self {
        self.base_url = base_url
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        self
    }

    pub fn endpoint(&self) -> String {
        if let Some(base) = &self.base_url {
            format!("{}/v1/messages", base.trim_end_matches('/'))
        } else {
            "https://api.anthropic.com/v1/messages".to_owned()
        }
    }

    /// Applies the correct authentication headers based on auth method.
    /// OAuth requires Bearer token + specific beta flags + Claude Code identity headers.
    fn authenticate(&self, req: RequestBuilder) -> RequestBuilder {
        match &self.auth {
            AnthropicAuth::ApiKey { api_key } => req.header("x-api-key", api_key),
            AnthropicAuth::OAuth { access_token } => req
                .bearer_auth(access_token)
                .header(
                    "anthropic-beta",
                    "claude-code-20250219,oauth-2025-04-20,fine-grained-tool-streaming-2025-05-14",
                )
                .header("user-agent", "claude-cli/1.0.0")
                .header("x-app", "cli"),
        }
    }

    pub fn is_oauth(&self) -> bool {
        matches!(self.auth, AnthropicAuth::OAuth { .. })
    }

    pub async fn chat(&self, mut request: ChatRequest) -> Result<ChatResponse> {
        let model = request.model.take().unwrap_or_else(|| self.model.clone());
        let body = to_anthropic_body(request, model, false, self.is_oauth());

        tracing::debug!(model = %body["model"].as_str().unwrap_or("unknown"), "anthropic chat request");

        let call_start = std::time::Instant::now();
        let response = self
            .authenticate(self.client.post(self.endpoint()))
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .timeout(std::time::Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| {
                AppError::ProviderFailed(ProviderFailure::request(
                    &e,
                    std::time::Duration::from_secs(60),
                ))
            })?;

        if !response.status().is_success() {
            let status = response.status();
            let err_body = response.text().await.unwrap_or_default();
            return Err(AppError::ProviderFailed(ProviderFailure::http(
                status, &err_body,
            )));
        }

        let payload: Value = response
            .json()
            .await
            .map_err(|e| AppError::Provider(format!("anthropic parse error: {e}")))?;

        let mut content = String::new();
        let mut tool_calls = Vec::new();
        if let Some(arr) = payload.get("content").and_then(Value::as_array) {
            for item in arr {
                if item.get("type").and_then(Value::as_str) == Some("text") {
                    content.push_str(item.get("text").and_then(Value::as_str).unwrap_or_default());
                }
                if item.get("type").and_then(Value::as_str) == Some("tool_use") {
                    tool_calls.push(ToolCall {
                        id: item
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        name: item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        arguments: item.get("input").cloned().unwrap_or_else(|| json!({})),
                    });
                }
            }
        }

        let usage = parse_anthropic_usage(&payload);
        let total_ms = Some(call_start.elapsed().as_millis() as i64);

        Ok(ChatResponse {
            content,
            tool_calls,
            rich_content: None,
            usage,
            finish_reason: payload
                .get("stop_reason")
                .and_then(Value::as_str)
                .unwrap_or("stop")
                .to_owned(),
            total_ms,
            ttft_ms: None,
        })
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let (tx, rx) = mpsc::channel(128);
        let model = request.model.clone().unwrap_or_else(|| self.model.clone());
        let body = to_anthropic_body(request, model, true, self.is_oauth());

        tracing::debug!(model = %body["model"].as_str().unwrap_or("unknown"), "anthropic stream_chat request");

        let call_start = std::time::Instant::now();
        let response = self
            .authenticate(self.client.post(self.endpoint()))
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .timeout(std::time::Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| {
                AppError::ProviderFailed(ProviderFailure::request(
                    &e,
                    std::time::Duration::from_secs(60),
                ))
            })?;

        if !response.status().is_success() {
            let status = response.status();
            let err_body = response.text().await.unwrap_or_default();
            return Err(AppError::ProviderFailed(ProviderFailure::http(
                status, &err_body,
            )));
        }

        crate::spawn_stream(tx.clone(), async move {
            let mut stream = response.bytes_stream();
            let mut buffer = String::new();

            // Accumulate streaming tool call inputs keyed by index.
            // Anthropic sends: content_block_start (type=tool_use, id, name)
            //                  content_block_delta (type=input_json_delta, partial_json)
            //                  content_block_stop
            let mut pending_tools: Vec<ToolCall> = Vec::new();
            let mut input_tokens: u32 = 0;
            let mut output_tokens: u32 = 0;
            let mut cache_read_tokens: Option<u32> = None;
            let mut cache_write_tokens: Option<u32> = None;
            // Track time-to-first-token (ms from request sent to first text/tool delta received).
            let mut ttft_ms: Option<i64> = None;

            while let Some(item) = stream.next().await {
                let chunk = match item {
                    Ok(chunk) => chunk,
                    Err(e) => {
                        let failure = ProviderFailure::stream(format!("stream dropped: {e}"));
                        let _ = tx.send(ChatChunk::failed(failure)).await;
                        return;
                    }
                };
                buffer.push_str(&String::from_utf8_lossy(&chunk));

                while let Some(idx) = buffer.find('\n') {
                    let line = buffer[..idx].trim().to_owned();
                    buffer = buffer[idx + 1..].to_owned();

                    if !line.starts_with("data:") {
                        continue;
                    }
                    let data = line.trim_start_matches("data:").trim();
                    if data.is_empty() {
                        continue;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };

                    let event_type = value.get("type").and_then(Value::as_str).unwrap_or("");

                    match event_type {
                        "error" => {
                            let message = value
                                .pointer("/error/message")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown error");
                            let failure =
                                ProviderFailure::stream(format!("stream error: {message}"));
                            let _ = tx.send(ChatChunk::failed(failure)).await;
                            return;
                        }
                        "message_start" => {
                            if let Some(u) = value.pointer("/message/usage") {
                                let (input, read, write) = anthropic_input_usage(u);
                                input_tokens += input;
                                cache_read_tokens = read;
                                cache_write_tokens = write;
                            }
                        }
                        "content_block_start" => {
                            if value.pointer("/content_block/type").and_then(Value::as_str)
                                == Some("tool_use")
                            {
                                let id = value
                                    .pointer("/content_block/id")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned();
                                let name = value
                                    .pointer("/content_block/name")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned();
                                pending_tools.push(ToolCall {
                                    id,
                                    name,
                                    arguments: json!({}),
                                });
                            }
                        }
                        "content_block_delta" => {
                            let index =
                                value.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                            // Text delta
                            if let Some(text) = value.pointer("/delta/text").and_then(Value::as_str)
                            {
                                // Record time-to-first-text-token (thinking deltas are excluded intentionally).
                                if ttft_ms.is_none() {
                                    ttft_ms = Some(call_start.elapsed().as_millis() as i64);
                                }
                                let _ = tx
                                    .send(ChatChunk {
                                        delta: text.to_owned(),
                                        tool_calls: Vec::new(),
                                        done: false,
                                        usage: None,
                                        thinking_delta: None,
                                        total_ms: None,
                                        ttft_ms: None,
                                        error: None,
                                    })
                                    .await;
                            }
                            // Thinking delta (extended thinking)
                            if let Some(thinking) =
                                value.pointer("/delta/thinking").and_then(Value::as_str)
                            {
                                let _ = tx
                                    .send(ChatChunk {
                                        delta: String::new(),
                                        tool_calls: Vec::new(),
                                        done: false,
                                        usage: None,
                                        thinking_delta: Some(thinking.to_owned()),
                                        total_ms: None,
                                        ttft_ms: None,
                                        error: None,
                                    })
                                    .await;
                            }
                            // Tool input delta — append partial JSON string
                            if let Some(partial) =
                                value.pointer("/delta/partial_json").and_then(Value::as_str)
                            {
                                // Route by the Anthropic content block index so that
                                // interleaved tool calls each accumulate their own JSON.
                                append_tool_partial(&mut pending_tools, index, partial);
                            }
                        }
                        "content_block_stop" => {
                            // Finalize the last pending tool call: parse accumulated JSON string.
                            if let Some(tool) = pending_tools.last_mut() {
                                if let Some(raw) = tool.arguments.as_str() {
                                    if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
                                        tool.arguments = parsed;
                                    }
                                }
                            }
                        }
                        "message_delta" => {
                            // Anthropic sends output_tokens in message_delta.usage
                            if let Some(u) = value.get("usage") {
                                output_tokens +=
                                    u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0)
                                        as u32;
                            }
                            // Emit accumulated tool calls once the message is finishing.
                            if !pending_tools.is_empty() {
                                let calls = std::mem::take(&mut pending_tools);
                                let _ = tx
                                    .send(ChatChunk {
                                        delta: String::new(),
                                        tool_calls: calls,
                                        done: false,
                                        usage: None,
                                        thinking_delta: None,
                                        total_ms: None,
                                        ttft_ms: None,
                                        error: None,
                                    })
                                    .await;
                            }
                        }
                        _ => {}
                    }
                }
            }

            // Flush any remaining tool calls in case message_delta was not received.
            if !pending_tools.is_empty() {
                let _ = tx
                    .send(ChatChunk {
                        delta: String::new(),
                        tool_calls: pending_tools,
                        done: false,
                        usage: None,
                        thinking_delta: None,
                        total_ms: None,
                        ttft_ms: None,
                        error: None,
                    })
                    .await;
            }

            let final_usage = if input_tokens > 0 || output_tokens > 0 {
                Some(Usage {
                    prompt_tokens: input_tokens,
                    completion_tokens: output_tokens,
                    total_tokens: input_tokens + output_tokens,
                    cache_read_tokens,
                    cache_write_tokens,
                    context_tokens: None,
                })
            } else {
                None
            };

            let _ = tx
                .send(ChatChunk {
                    delta: String::new(),
                    tool_calls: Vec::new(),
                    done: true,
                    usage: final_usage,
                    thinking_delta: None,
                    total_ms: Some(call_start.elapsed().as_millis() as i64),
                    ttft_ms,
                    error: None,
                })
                .await;
        });

        Ok(rx)
    }
}

/// Append `partial` JSON string to the tool at position `index` in `pending_tools`.
/// Uses the Anthropic content block index rather than always targeting the last entry,
/// ensuring interleaved tool calls each accumulate their own JSON arguments correctly.
fn append_tool_partial(pending_tools: &mut [ToolCall], index: usize, partial: &str) {
    if let Some(tool) = pending_tools.get_mut(index) {
        if let Some(s) = tool.arguments.as_str() {
            tool.arguments = serde_json::json!(format!("{s}{partial}"));
        } else {
            tool.arguments = serde_json::json!(partial);
        }
    }
}

const CLAUDE_CODE_IDENTITY: &str = "You are Claude Code, Anthropic's official CLI for Claude.";

/// Strip unpaired Unicode surrogates that would cause Anthropic API errors.
fn sanitize_surrogates(s: &str) -> String {
    s.chars()
        .filter(|c| {
            let code = *c as u32;
            // Filter out surrogate range (shouldn't appear in valid UTF-8 Rust strings,
            // but guard against edge cases from external data).
            !(0xD800..=0xDFFF).contains(&code)
        })
        .collect()
}

fn estimate_tokens(s: &str) -> usize {
    (s.chars().count() / 4).max(1)
}

fn to_anthropic_body(request: ChatRequest, model: String, stream: bool, is_oauth: bool) -> Value {
    let mut breakpoints_count = 0;

    let min_cacheable = if model.to_lowercase().contains("haiku") {
        2048
    } else {
        1024
    };

    let mut system_blocks: Vec<Value> = Vec::new();
    if is_oauth {
        system_blocks.push(json!({"type": "text", "text": CLAUDE_CODE_IDENTITY}));
    }

    let raw_layers: Vec<String> = if let Some(layers) = &request.system_layers {
        if !layers.is_empty() {
            layers.clone()
        } else {
            let s = request
                .messages
                .iter()
                .filter(|m| matches!(m.role, rushdino_common::models::Role::System))
                .map(|m| m.content.clone())
                .collect::<Vec<_>>()
                .join("\n\n");
            if s.is_empty() {
                vec![]
            } else {
                vec![s]
            }
        }
    } else {
        let s = request
            .messages
            .iter()
            .filter(|m| matches!(m.role, rushdino_common::models::Role::System))
            .map(|m| m.content.clone())
            .collect::<Vec<_>>()
            .join("\n\n");
        if s.is_empty() {
            vec![]
        } else {
            vec![s]
        }
    };

    let system_has_breakpoint = request.messages.iter().any(|m| {
        matches!(m.role, rushdino_common::models::Role::System) && m.cache_breakpoint == Some(true)
    });

    let mut merged_layers: Vec<String> = Vec::new();
    let mut pending = String::new();
    for layer in raw_layers {
        let combined = if pending.is_empty() {
            layer
        } else {
            format!("{pending}\n\n{layer}")
        };
        if estimate_tokens(&combined) >= min_cacheable {
            merged_layers.push(combined);
            pending.clear();
        } else {
            pending = combined;
        }
    }
    if !pending.is_empty() {
        merged_layers.push(pending);
    }

    let breakpoint_idx = merged_layers
        .iter()
        .rposition(|l| estimate_tokens(l) >= min_cacheable)
        .or_else(|| {
            if system_has_breakpoint && !merged_layers.is_empty() {
                Some(merged_layers.len() - 1)
            } else {
                None
            }
        });

    for (idx, layer) in merged_layers.into_iter().enumerate() {
        let text = sanitize_surrogates(&layer);
        if Some(idx) == breakpoint_idx && breakpoints_count < 4 {
            system_blocks.push(json!({
                "type": "text",
                "text": text,
                "cache_control": { "type": "ephemeral" }
            }));
            breakpoints_count += 1;
        } else {
            system_blocks.push(json!({
                "type": "text",
                "text": text
            }));
        }
    }

    let rolling_bp_id = request
        .messages
        .iter()
        .filter(|m| {
            !matches!(m.role, rushdino_common::models::Role::System)
                && m.is_ephemeral != Some(true)
                && m.cache_breakpoint == Some(true)
        })
        .map(|m| m.id.clone())
        .next_back();

    let mut merged: Vec<Value> = Vec::new();
    for m in request
        .messages
        .into_iter()
        .filter(|m| !matches!(m.role, rushdino_common::models::Role::System))
    {
        let role = if matches!(m.role, rushdino_common::models::Role::Assistant) {
            "assistant"
        } else {
            "user"
        };
        let is_bp = rolling_bp_id.as_deref() == Some(&m.id) && breakpoints_count < 4;
        if is_bp {
            breakpoints_count += 1;
        }

        if let Some(last) = merged.last_mut() {
            if last.get("role").and_then(Value::as_str) == Some(role) {
                if m.is_ephemeral == Some(true)
                    || last
                        .get("_has_blocks")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                {
                    if let Some(prev_str) = last["content"].as_str() {
                        let prev_text = prev_str.to_owned();
                        last["content"] = json!([{"type": "text", "text": prev_text}]);
                        last["_has_blocks"] = json!(true);
                    }
                    let mut block =
                        json!({"type": "text", "text": sanitize_surrogates(&m.content)});
                    if is_bp {
                        block["cache_control"] = json!({"type": "ephemeral"});
                    }
                    last["content"].as_array_mut().unwrap().push(block);
                    continue;
                } else if is_bp {
                    let prev_str = last["content"].as_str().unwrap_or_default().to_owned();
                    last["content"] = json!([
                        {"type": "text", "text": prev_str},
                        {
                            "type": "text",
                            "text": sanitize_surrogates(&m.content),
                            "cache_control": {"type": "ephemeral"}
                        }
                    ]);
                    last["_has_blocks"] = json!(true);
                    continue;
                } else {
                    let prev = last["content"].as_str().unwrap_or_default().to_owned();
                    last["content"] =
                        json!(format!("{prev}\n\n{}", sanitize_surrogates(&m.content)));
                    continue;
                }
            }
        }

        if m.is_ephemeral == Some(true) {
            merged.push(json!({
                "role": role,
                "content": [
                    {"type": "text", "text": sanitize_surrogates(&m.content)}
                ],
                "_has_blocks": true
            }));
        } else if is_bp {
            merged.push(json!({
                "role": role,
                "content": [
                    {
                        "type": "text",
                        "text": sanitize_surrogates(&m.content),
                        "cache_control": {"type": "ephemeral"}
                    }
                ],
                "_has_blocks": true
            }));
        } else {
            merged.push(json!({
                "role": role,
                "content": sanitize_surrogates(&m.content)
            }));
        }
    }

    for msg in &mut merged {
        if let Some(obj) = msg.as_object_mut() {
            obj.remove("_has_blocks");
        }
    }

    let messages = merged;

    let tools = request.tools.map(|defs| {
        defs.into_iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                })
            })
            .collect::<Vec<_>>()
    });

    // Opus 4.6 and Sonnet 4.6 use adaptive thinking (model decides when/how much).
    // Older models use budget-based thinking with an explicit token budget.
    let is_adaptive_model = model.contains("opus-4-6") || model.contains("sonnet-4-6");

    let thinking_level = request.thinking_level.as_ref();
    let thinking_budget = thinking_level.and_then(|l| l.anthropic_budget_tokens());
    let thinking_effort = thinking_level.and_then(|l| l.anthropic_effort());

    // When budget-based thinking is enabled, max_tokens must exceed budget_tokens.
    let max_tokens = if !is_adaptive_model {
        match (request.max_tokens, thinking_budget) {
            (Some(mt), Some(budget)) => mt.max(budget + 1024),
            (None, Some(budget)) => budget + 1024,
            (Some(mt), None) => mt,
            (None, None) => 1024,
        }
    } else {
        request.max_tokens.unwrap_or(16384)
    };

    let mut body = json!({
        "model": model,
        "messages": messages,
        "max_tokens": max_tokens,
        "stream": stream,
    });

    if !system_blocks.is_empty() {
        body["system"] = json!(system_blocks);
    }

    if let Some(tools_vec) = tools {
        if !tools_vec.is_empty() {
            body["tools"] = json!(tools_vec);
        }
    }

    let thinking_enabled = thinking_level.is_some_and(|l| *l != ThinkingLevel::Off);

    if thinking_enabled {
        if is_adaptive_model {
            // Adaptive thinking: model decides when and how much to think.
            body["thinking"] = json!({ "type": "adaptive" });
            if let Some(effort) = thinking_effort {
                body["output_config"] = json!({ "effort": effort });
            }
        } else if let Some(budget) = thinking_budget {
            // Budget-based thinking for older models.
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
            body["temperature"] = json!(1);
        }
    } else if let Some(temperature) = request.temperature {
        body["temperature"] = json!(temperature);
    }

    body
}

/// Anthropic's `input_tokens` excludes cache reads and writes; the returned
/// total adds them back.
fn anthropic_input_usage(u: &Value) -> (u32, Option<u32>, Option<u32>) {
    let field = |name: &str| u.get(name).and_then(Value::as_u64).map(|v| v as u32);
    let read = field("cache_read_input_tokens");
    let write = field("cache_creation_input_tokens");
    let input = field("input_tokens").unwrap_or(0) + read.unwrap_or(0) + write.unwrap_or(0);
    (input, read, write)
}

fn parse_anthropic_usage(payload: &Value) -> Option<Usage> {
    let u = payload.get("usage")?;
    let (input, cache_read_tokens, cache_write_tokens) = anthropic_input_usage(u);
    let output = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
    if input == 0 && output == 0 {
        return None;
    }
    Some(Usage {
        prompt_tokens: input,
        completion_tokens: output,
        total_tokens: input + output,
        cache_read_tokens,
        cache_write_tokens,
        context_tokens: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::models::ToolCall;
    use serde_json::json;

    #[test]
    fn append_tool_partial_routes_by_index() {
        // Two pending tool calls
        let mut tools: Vec<ToolCall> = vec![
            ToolCall {
                id: "t1".into(),
                name: "tool_a".into(),
                arguments: json!(""),
            },
            ToolCall {
                id: "t2".into(),
                name: "tool_b".into(),
                arguments: json!(""),
            },
        ];

        // index=0 → tool_a gets partial `{"k`
        append_tool_partial(&mut tools, 0, r#"{"k"#);
        // index=1 → tool_b gets partial `{"x`
        append_tool_partial(&mut tools, 1, r#"{"x"#);
        // index=0 → tool_a gets closing `":1}`
        append_tool_partial(&mut tools, 0, r#"":1}"#);
        // index=1 → tool_b gets closing `":2}`
        append_tool_partial(&mut tools, 1, r#"":2}"#);

        assert_eq!(tools[0].arguments.as_str().unwrap(), r#"{"k":1}"#);
        assert_eq!(tools[1].arguments.as_str().unwrap(), r#"{"x":2}"#);
    }

    #[test]
    fn usage_counts_cached_input_as_prompt() {
        let usage = parse_anthropic_usage(&json!({"usage": {
            "input_tokens": 50,
            "cache_read_input_tokens": 900,
            "cache_creation_input_tokens": 100,
            "output_tokens": 20,
        }}))
        .expect("usage");
        assert_eq!(usage.prompt_tokens, 1050);
        assert_eq!(usage.cache_read_tokens, Some(900));
        assert_eq!(usage.cache_write_tokens, Some(100));
        assert_eq!(usage.total_tokens, 1070);
    }

    #[test]
    fn anthropic_body_system_layers_forward_merging() {
        let l1 = "small static layer. ".repeat(10); // ~50 tokens (< 1024)
        let l2 = "large slow layer with lots of skills and documentation. ".repeat(100); // > 1024 tokens
        let l3 = "user preferences summary.".to_owned();

        let req = ChatRequest {
            messages: vec![rushdino_common::models::Message::new(
                "u1",
                rushdino_common::models::Role::User,
                "hello",
            )],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: None,
            prompt_cache_key: None,
            system_layers: Some(vec![l1, l2, l3]),
        };

        let body = to_anthropic_body(req, "claude-3-7-sonnet".into(), false, false);
        let system = body["system"].as_array().expect("system blocks array");
        // l1 (< 1024) merged forward into l2 (combined >= 1024)
        // l3 remains as its own block
        assert_eq!(system.len(), 2);
        // Breakpoint placed on the last layer >= 1024 (the merged l1+l2 block)
        assert_eq!(system[0]["cache_control"]["type"], "ephemeral");
        assert!(system[1].get("cache_control").is_none());
    }

    #[test]
    fn anthropic_body_rolling_history_and_ephemeral() {
        let mut msg_sys = rushdino_common::models::Message::new(
            "s1",
            rushdino_common::models::Role::System,
            "system prompt layer ".repeat(300), // > 1024 tokens
        );
        msg_sys.cache_breakpoint = Some(true);

        let msg_u1 = rushdino_common::models::Message::new(
            "u1",
            rushdino_common::models::Role::User,
            "turn 1 user",
        );
        let mut msg_a1 = rushdino_common::models::Message::new(
            "a1",
            rushdino_common::models::Role::Assistant,
            "turn 1 assistant",
        );
        msg_a1.cache_breakpoint = Some(true);

        let mut msg_ephem = rushdino_common::models::Message::new(
            "e1",
            rushdino_common::models::Role::User,
            "graph context block",
        );
        msg_ephem.is_ephemeral = Some(true);

        let msg_u2 = rushdino_common::models::Message::new(
            "u2",
            rushdino_common::models::Role::User,
            "turn 2 user",
        );

        let req = ChatRequest {
            messages: vec![msg_sys, msg_u1, msg_a1, msg_ephem, msg_u2],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: None,
            prompt_cache_key: None,
            system_layers: None,
        };

        let body = to_anthropic_body(req, "claude-3-7-sonnet".into(), false, false);
        let messages = body["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 3); // User 1, Assistant 1, (Ephemeral + User 2)

        // Assistant 1 has rolling cache breakpoint
        let a1_content = messages[1]["content"]
            .as_array()
            .expect("a1 content blocks");
        assert_eq!(a1_content[0]["cache_control"]["type"], "ephemeral");

        // Turn 2 User message combines Ephemeral block + Latest user input
        let u2_content = messages[2]["content"]
            .as_array()
            .expect("u2 content blocks");
        assert_eq!(u2_content.len(), 2);
        assert_eq!(u2_content[0]["text"], "graph context block");
        assert_eq!(u2_content[1]["text"], "turn 2 user");
        assert!(u2_content[0].get("cache_control").is_none());
        assert!(u2_content[1].get("cache_control").is_none());
    }

    #[test]
    fn anthropic_body_haiku_threshold_2048() {
        // ~1200 tokens: >= 1024 but < 2048
        let l1 = "text for haiku layer. ".repeat(250);
        let req = ChatRequest {
            messages: vec![rushdino_common::models::Message::new(
                "u1",
                rushdino_common::models::Role::User,
                "hello",
            )],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: None,
            prompt_cache_key: None,
            system_layers: Some(vec![l1]),
        };

        // For sonnet (min 1024), gets breakpoint
        let body_sonnet = to_anthropic_body(req.clone(), "claude-3-7-sonnet".into(), false, false);
        assert_eq!(
            body_sonnet["system"][0]["cache_control"]["type"],
            "ephemeral"
        );

        // For haiku (min 2048), does not get breakpoint because < 2048 tokens
        let body_haiku = to_anthropic_body(req, "claude-3-5-haiku".into(), false, false);
        assert!(body_haiku["system"][0].get("cache_control").is_none());
    }
}
