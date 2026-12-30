//! Shared helpers for the OpenAI Responses API (`responses` and `codex_responses`).

use std::collections::HashMap;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use reqwest::Response;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use rushdino_common::{
    models::{ToolCall, ToolImage, UserAttachment},
    ProviderFailure,
};

use crate::types::{ChatChunk, ChatRequest, ToolDefinition, Usage};

pub(super) fn extract_system_prompt(request: &ChatRequest) -> Option<String> {
    request
        .system_layers
        .as_ref()
        .filter(|layers| !layers.is_empty())
        .map(|layers| layers.join("\n\n"))
        .or_else(|| {
            request
                .messages
                .iter()
                .find(|m| m.role == rushdino_common::models::Role::System)
                .map(|m| m.content.clone())
        })
}

pub fn normalize_responses_tool_call_id(id: &str, allowed: bool) -> String {
    if !allowed || !id.contains('|') {
        return id.to_owned();
    }

    let mut parts = id.splitn(2, '|');
    let call_id = parts.next().unwrap_or("");
    let item_id = parts.next().unwrap_or("");

    let sanitize = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };

    let sanitized_call = sanitize(call_id);
    let item_sanitized = sanitize(item_id);

    // Responses API requires item_id to start with "fc_".
    let mut sanitized_item = if !item_sanitized.starts_with("fc_") {
        format!("fc_{}", item_sanitized)
    } else {
        item_sanitized
    };

    // Enforce 64-char limit without prefix-truncation collisions.
    if sanitized_item.len() > 64 {
        let item_hash = rushdino_common::digest::sha256_hex(item_id.as_bytes());
        let prefix = sanitized_item[..47].trim_end_matches('_');
        sanitized_item = format!("{prefix}_{}", &item_hash[..16]);
    }
    let sanitized_item = sanitized_item.trim_end_matches('_').to_owned();

    // Keep call_id globally unique for function_call_output correlation.
    let composite_hash = rushdino_common::digest::sha256_hex(id.as_bytes());
    let mut call_prefix = sanitized_call.trim_end_matches('_').to_owned();
    if call_prefix.is_empty() {
        call_prefix = "call".to_owned();
    }
    call_prefix.truncate(call_prefix.len().min(39));
    let unique_call = format!("{call_prefix}_{}", &composite_hash[..24]);
    format!("{}|{}", unique_call, sanitized_item)
}

/// Builds a Responses API assistant message ID (`msg_...`, <= 64 chars) from a persisted
/// `Message::id` so prefix items never shift IDs when earlier items change.
pub fn stable_responses_message_id(id: &str, fallback_index: usize) -> String {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return format!("msg_{fallback_index}");
    }
    let sanitized: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let prefixed = if sanitized.starts_with("msg_") {
        sanitized
    } else {
        format!("msg_{sanitized}")
    };
    if prefixed.len() <= 64 {
        return prefixed;
    }
    let hash = rushdino_common::digest::sha256_hex(trimmed.as_bytes());
    let head = prefixed[..47].trim_end_matches('_');
    format!("{head}_{}", &hash[..16])
}

#[derive(Debug, Clone, Default)]
pub struct ConvertResponsesMessagesOptions {
    pub include_system_prompt: bool,
}

pub(super) fn input_image(image: &ToolImage) -> Value {
    json!({
        "type": "input_image",
        "image_url": format!("data:{};base64,{}", image.mime_type, STANDARD.encode(&image.data))
    })
}

fn input_audio(mime_type: &str, data: &[u8]) -> Value {
    json!({
        "type": "input_audio",
        "audio_url": format!("data:{mime_type};base64,{}", STANDARD.encode(data))
    })
}

pub fn convert_responses_messages(
    messages: &[rushdino_common::models::Message],
    system_prompt: Option<&str>,
    is_reasoning_model: bool,
    allowed_tool_call_providers: &std::collections::HashSet<String>,
    provider: &str,
    options: &ConvertResponsesMessagesOptions,
) -> Vec<Value> {
    use rushdino_common::models::Role;

    let allowed = allowed_tool_call_providers.contains(provider);
    let mut result: Vec<Value> = Vec::new();

    if options.include_system_prompt {
        if let Some(sys) = system_prompt {
            let role = if is_reasoning_model {
                "developer"
            } else {
                "system"
            };
            result.push(json!({ "role": role, "content": sys }));
        }
    }

    for (msg_index, msg) in messages.iter().enumerate() {
        match msg.role {
            Role::System => {}

            Role::User => {
                let mut content = vec![json!({
                    "type": "input_text",
                    "text": &msg.content
                })];
                for attachment in &msg.attachments {
                    match attachment {
                        UserAttachment::Image(image) => content.push(input_image(image)),
                        UserAttachment::File {
                            filename,
                            mime_type,
                            data,
                        } => {
                            content.push(json!({
                                "type": "input_file",
                                "filename": filename,
                                "file_data": format!(
                                    "data:{mime_type};base64,{}",
                                    STANDARD.encode(data)
                                )
                            }));
                        }
                        UserAttachment::Audio {
                            mime_type, data, ..
                        } => {
                            content.push(input_audio(mime_type, data));
                        }
                    }
                }
                result.push(json!({
                    "role": "user",
                    "content": content
                }));
            }

            Role::Assistant => {
                let mut output: Vec<Value> = Vec::new();

                if !msg.content.trim().is_empty() {
                    let msg_id = stable_responses_message_id(&msg.id, msg_index);
                    output.push(json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{
                            "type": "output_text",
                            "text": &msg.content,
                            "annotations": []
                        }],
                        "status": "completed",
                        "id": msg_id
                    }));
                }

                if let Some(calls) = &msg.tool_calls {
                    for call in calls {
                        let id_normalized = normalize_responses_tool_call_id(&call.id, allowed);
                        let (call_id, item_id) = match id_normalized.split_once('|') {
                            Some((a, b)) => (a, Some(b)),
                            None => (id_normalized.as_str(), None),
                        };

                        let mut fc = json!({
                            "type": "function_call",
                            "call_id": call_id,
                            "name": call.name,
                            "arguments": call.arguments.to_string()
                        });
                        if let Some(iid) = item_id {
                            fc["id"] = json!(iid);
                        }
                        output.push(fc);
                    }
                }

                if !output.is_empty() {
                    result.extend(output);
                }
            }

            Role::Tool => {
                // Match the canonical call_id used by its assistant function_call.
                let normalized = normalize_responses_tool_call_id(&msg.id, allowed);
                let call_id = normalized.split('|').next().unwrap_or(&normalized);

                let mut media = Vec::new();
                if let Some(image) = &msg.tool_image {
                    media.push(input_image(image));
                }
                for attachment in &msg.attachments {
                    if let UserAttachment::Audio {
                        mime_type, data, ..
                    } = attachment
                    {
                        media.push(input_audio(mime_type, data));
                    }
                }
                let output = if media.is_empty() {
                    json!(&msg.content)
                } else {
                    media.insert(0, json!({"type": "input_text", "text": &msg.content}));
                    Value::Array(media)
                };
                result.push(json!({
                    "type": "function_call_output",
                    "call_id": call_id,
                    "output": output
                }));
            }
        }
    }

    result
}

pub fn convert_responses_tools(tools: &[ToolDefinition], strict: Option<bool>) -> Vec<Value> {
    let strict_val = strict.unwrap_or(false);
    tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.parameters,
                "strict": strict_val
            })
        })
        .collect()
}

#[derive(Default)]
struct ResponseTextItem {
    phase: Option<String>,
    pending: String,
    first_ms: Option<i64>,
    emitted: bool,
    done: bool,
}

/// Items are announced in response order. Hold a later message while an earlier
/// one can still produce text, even if their deltas or phase labels interleave.
#[derive(Default)]
struct ResponseTextState {
    items: Vec<ResponseTextItem>,
    ids: HashMap<String, usize>,
    indexes: HashMap<u64, usize>,
    next: usize,
    emitted: bool,
}

impl ResponseTextState {
    fn slot(&mut self, id: Option<&str>, index: Option<u64>) -> Option<usize> {
        if id.is_none() && index.is_none() {
            return None;
        }
        let existing = id
            .and_then(|id| self.ids.get(id))
            .or_else(|| index.and_then(|i| self.indexes.get(&i)))
            .copied();
        let slot = existing.unwrap_or_else(|| {
            self.items.push(ResponseTextItem::default());
            self.items.len() - 1
        });
        if let Some(id) = id {
            if !self.ids.contains_key(id) {
                self.ids.insert(id.to_owned(), slot);
            }
        }
        if let Some(index) = index {
            self.indexes.entry(index).or_insert(slot);
        }
        Some(slot)
    }

    fn note_item(&mut self, item: &Value, index: Option<u64>, done: bool) {
        if let Some(slot) = self.slot(item["id"].as_str(), index) {
            let entry = &mut self.items[slot];
            if let Some(phase) = item["phase"].as_str() {
                entry.phase = Some(phase.to_owned());
            }
            entry.done |= done;
        }
    }

    async fn flush(&mut self, tx: &mpsc::Sender<ChatChunk>, ttft_ms: &mut Option<i64>, end: bool) {
        while let Some(item) = self.items.get_mut(self.next) {
            if item.phase.as_deref() == Some("commentary") {
                item.pending.clear();
            } else {
                // An unphased delta may be commentary until the terminal response
                // labels it. Buffering is necessary to avoid publishing it early;
                // a legacy stream with no labels cannot disambiguate the two.
                if item.phase.is_none() && !end {
                    break;
                }
                if !item.pending.is_empty() {
                    let mut text = std::mem::take(&mut item.pending);
                    if self.emitted && !item.emitted {
                        text.insert_str(0, "\n\n");
                    }
                    self.emitted = true;
                    item.emitted = true;
                    if ttft_ms.is_none() {
                        *ttft_ms = item.first_ms;
                    }
                    let _ = tx.send(ChatChunk::text(text)).await;
                }
                if !item.done && !end {
                    break;
                }
            }
            self.next += 1;
        }
    }
}

pub async fn process_responses_stream(
    response: Response,
    tx: mpsc::Sender<ChatChunk>,
    call_start: Instant,
) {
    let mut decoder = ResponsesDecoder::new(call_start);
    let mut stream = response.bytes_stream();
    let mut buffer = crate::http::SseLineBuffer::default();

    while let Some(item) = decoder.watchdog.next(&mut stream).await {
        let chunk = match item {
            Ok(chunk) => chunk,
            Err(e) => {
                let _ = tx.send(ChatChunk::failed(e)).await;
                return;
            }
        };
        buffer.push_chunk(&chunk);

        while let Some(line_bytes) = buffer.next_line() {
            let line_cow = String::from_utf8_lossy(line_bytes);
            let line = line_cow.trim();
            if !line.starts_with("data:") {
                continue;
            }
            let data = line.trim_start_matches("data:").trim();
            if data == "[DONE]" {
                decoder
                    .text_state
                    .flush(&tx, &mut decoder.ttft_ms, true)
                    .await;
                let _ = tx
                    .send(ChatChunk {
                        finish_reason: Some("unknown".to_owned()),
                        ttft_ms: decoder.ttft_ms,
                        total_ms: Some(call_start.elapsed().as_millis() as i64),
                        ..ChatChunk::end()
                    })
                    .await;
                return;
            }

            let Ok(event) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            if !matches!(decoder.event(event, &tx).await, Decode::More) {
                return;
            }
        }
        buffer.compact();
    }

    let failure = ProviderFailure::stream("stream ended before the response completed");
    let _ = tx.send(ChatChunk::failed(failure)).await;
}

pub(super) enum Decode {
    More,
    Complete,
    Failed,
}

/// One response, regardless of whether events arrive as SSE lines or WebSocket frames.
pub(super) struct ResponsesDecoder {
    pub(super) watchdog: crate::http::StreamWatchdog,
    call_start: Instant,
    ttft_ms: Option<i64>,
    pending_calls: HashMap<String, (String, String)>,
    // Argument deltas are keyed by item_id rather than call_id.
    item_to_call: HashMap<String, String>,
    text_state: ResponseTextState,
}

impl ResponsesDecoder {
    pub(super) fn new(call_start: Instant) -> Self {
        Self {
            watchdog: crate::http::StreamWatchdog::new(call_start),
            call_start,
            ttft_ms: None,
            pending_calls: HashMap::new(),
            item_to_call: HashMap::new(),
            text_state: ResponseTextState::default(),
        }
    }

    pub(super) async fn event(&mut self, event: Value, tx: &mpsc::Sender<ChatChunk>) -> Decode {
        let Self {
            watchdog,
            call_start,
            ttft_ms,
            pending_calls,
            item_to_call,
            text_state,
        } = self;
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();

        if (matches!(
            event_type,
            "response.output_text.delta"
                | "response.refusal.delta"
                | "response.function_call_arguments.delta"
                | "response.reasoning_summary_text.delta"
                | "response.reasoning_text.delta"
        ) && event
            .get("delta")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty()))
            || (matches!(
                event_type,
                "response.output_item.added" | "response.output_item.done"
            ) && event.pointer("/item/type").and_then(Value::as_str) == Some("function_call"))
        {
            watchdog.progress();
        }

        match event_type {
            "response.output_item.added" => {
                if let Some(item_obj) = event.get("item") {
                    let item_type = item_obj
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or_default();

                    if item_type == "message" {
                        text_state.note_item(item_obj, event["output_index"].as_u64(), false);
                    } else if item_type == "function_call" {
                        let item_id = item_obj
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let call_id = item_obj
                            .get("call_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let name = item_obj
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        if !item_id.is_empty() && !call_id.is_empty() {
                            item_to_call.insert(item_id, call_id.clone());
                        }
                        pending_calls
                            .entry(call_id)
                            .or_insert((name, String::new()));
                    }
                }
            }

            "response.output_text.delta" | "response.refusal.delta" => {
                let delta = event
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !delta.is_empty() {
                    let item_id = event.get("item_id").and_then(Value::as_str);
                    let index = event.get("output_index").and_then(Value::as_u64);
                    let received_ms = call_start.elapsed().as_millis() as i64;
                    if let Some(slot) = text_state.slot(item_id, index) {
                        let item = &mut text_state.items[slot];
                        if item.phase.as_deref() == Some("commentary") {
                            return Decode::More;
                        }
                        item.pending.push_str(delta);
                        item.first_ms.get_or_insert(received_ms);
                        text_state.flush(tx, ttft_ms, false).await;
                    } else {
                        // Legacy streams contain only ordinary answer deltas.
                        text_state.emitted = true;
                        ttft_ms.get_or_insert(received_ms);
                        let _ = tx.send(ChatChunk::text(delta)).await;
                    }
                }
            }

            "response.function_call_arguments.delta" => {
                let direct_call_id = event
                    .get("call_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let item_id = event
                    .get("item_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let delta = event
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let resolved_call_id = if !direct_call_id.is_empty() {
                    direct_call_id
                } else {
                    item_to_call
                        .get(item_id)
                        .map(String::as_str)
                        .unwrap_or_default()
                };
                if let Some(entry) = pending_calls.get_mut(resolved_call_id) {
                    entry.1.push_str(delta);
                }
            }

            "response.output_item.done" => {
                if let Some(item_obj) = event.get("item") {
                    let item_type = item_obj
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or_default();

                    if item_type == "message" {
                        text_state.note_item(item_obj, event["output_index"].as_u64(), true);
                        text_state.flush(tx, ttft_ms, false).await;
                    } else if item_type == "function_call" {
                        let item_arguments = item_obj
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let call_id = item_obj
                            .get("call_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let item_obj_id = item_obj
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        if !item_obj_id.is_empty() {
                            item_to_call.remove(&item_obj_id);
                        }

                        if let Some((name, args_str)) = pending_calls.remove(&call_id) {
                            let final_args = if args_str.is_empty() {
                                item_arguments.as_str()
                            } else {
                                args_str.as_str()
                            };
                            let arguments =
                                serde_json::from_str(final_args).unwrap_or_else(|_| json!({}));
                            // Preserve both IDs for downstream Responses/Completions ID normalization.
                            let id = if item_obj_id.is_empty() {
                                call_id.clone()
                            } else {
                                format!("{}|{}", call_id, item_obj_id)
                            };
                            let _ = tx
                                .send(ChatChunk::calls(vec![ToolCall {
                                    id,
                                    name,
                                    arguments,
                                }]))
                                .await;
                        }
                    }
                }
            }

            "response.completed" | "response.done" | "response.incomplete" => {
                tracing::debug!(
                    reported_tier = event
                        .pointer("/response/service_tier")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("unreported"),
                    "Responses completion"
                );
                if event.pointer("/response/status").and_then(Value::as_str) == Some("failed") {
                    let message = event
                        .pointer("/response/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("response failed");
                    let _ = tx
                        .send(ChatChunk::failed(ProviderFailure::stream(format!(
                            "stream error: {message}"
                        ))))
                        .await;
                    return Decode::Failed;
                }
                if let Some(items) = event.pointer("/response/output").and_then(Value::as_array) {
                    for (index, item) in items.iter().enumerate() {
                        if item.get("type").and_then(Value::as_str) == Some("message") {
                            text_state.note_item(item, Some(index as u64), true);
                        }
                    }
                }
                text_state.flush(tx, ttft_ms, true).await;
                let finish_reason = if event_type == "response.incomplete"
                    || event.pointer("/response/status").and_then(Value::as_str)
                        == Some("incomplete")
                {
                    Some(
                        match event
                            .pointer("/response/incomplete_details/reason")
                            .and_then(Value::as_str)
                        {
                            Some("max_output_tokens") => "length",
                            Some(reason) => reason,
                            None => "incomplete",
                        }
                        .to_owned(),
                    )
                } else {
                    None
                };
                let usage = event.pointer("/response/usage").and_then(|u| {
                    let input = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let output = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    if input == 0 && output == 0 {
                        return None;
                    }
                    Some(Usage {
                        prompt_tokens: input,
                        completion_tokens: output,
                        total_tokens: input + output,
                        cache_read_tokens: u
                            .pointer("/input_tokens_details/cached_tokens")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32),
                        ..Usage::default()
                    })
                });
                let _ = tx
                    .send(ChatChunk {
                        usage,
                        finish_reason,
                        ttft_ms: *ttft_ms,
                        total_ms: Some(call_start.elapsed().as_millis() as i64),
                        ..ChatChunk::end()
                    })
                    .await;
                return Decode::Complete;
            }

            "error" => {
                let event = event.get("error").unwrap_or(&event);
                let code = event
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let msg = event
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Unknown error");
                let failure = ProviderFailure::stream(format!("stream error {code}: {msg}"));
                let _ = tx.send(ChatChunk::failed(failure)).await;
                return Decode::Failed;
            }

            "response.failed" => {
                let message = event
                    .pointer("/response/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("response failed");
                let failure = ProviderFailure::stream(format!("stream error: {message}"));
                let _ = tx.send(ChatChunk::failed(failure)).await;
                return Decode::Failed;
            }

            "response.reasoning_summary_text.delta" => {
                if let Some(text) = event.get("delta").and_then(Value::as_str) {
                    let _ = tx.send(ChatChunk::thinking(text.to_owned())).await;
                }
            }

            _ => {}
        }
        Decode::More
    }
}

#[cfg(test)]
#[path = "responses_shared_stream_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "responses_timing_tests.rs"]
mod timing_tests;

#[cfg(test)]
#[path = "responses_shared_tests.rs"]
mod id_tests;
