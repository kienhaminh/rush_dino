//! Shared utilities for the OpenAI Responses API.
//!
//! Translated from `openai_responses_shared.ts`.  Contains:
//! - Message conversion (`convertResponsesMessages`)
//! - Tool conversion (`convertResponsesTools`)
//! - Stream processing (`processResponsesStream`)
//!
//! Used by both `responses.rs` (direct OpenAI) and `codex_responses.rs` (Codex).

use std::collections::HashMap;

use reqwest::Response;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use rushdino_common::{models::ToolCall, ProviderFailure};

use crate::types::{ChatChunk, ToolDefinition, Usage};

/// Normalise a single tool call ID for the Responses API.
///
/// Providers in `allowed_providers` use the pipe-separated `{call_id}|{item_id}`
/// format when passing IDs back from a previous Responses-API session.
/// Others keep IDs as-is.
pub fn normalize_responses_tool_call_id(id: &str, allowed: bool) -> String {
    if !allowed || !id.contains('|') {
        return id.to_owned();
    }

    let mut parts = id.splitn(2, '|');
    let call_id = parts.next().unwrap_or("");
    let item_id = parts.next().unwrap_or("");

    // Sanitise: only ASCII alphanumeric, dash, underscore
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

    // Responses API requires item_id to start with "fc_"
    let mut sanitized_item = if !item_sanitized.starts_with("fc_") {
        format!("fc_{}", item_sanitized)
    } else {
        item_sanitized
    };

    // Keep IDs within the Responses API's 64-character limit without making
    // long IDs that share a prefix collide after truncation.
    if sanitized_item.len() > 64 {
        let item_hash = rushdino_common::digest::sha256_hex(item_id.as_bytes());
        let prefix = sanitized_item[..47].trim_end_matches('_');
        sanitized_item = format!("{prefix}_{}", &item_hash[..16]);
    }
    let sanitized_item = sanitized_item.trim_end_matches('_').to_owned();

    // The Responses API correlates function_call_output entries by call_id.
    // Keep that ID unique when a provider repeats its call_id across output
    // items, while retaining item_id separately for continued Responses input.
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

// ---------------------------------------------------------------------------
// Message conversion
// ---------------------------------------------------------------------------

/// Options for `convert_responses_messages`.
#[derive(Debug, Clone, Default)]
pub struct ConvertResponsesMessagesOptions {
    /// Whether to prepend the system prompt (default: true).
    pub include_system_prompt: bool,
}

/// Convert internal messages to the Responses API `input` array.
/// Mirrors `convertResponsesMessages` in the TypeScript source.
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

    // System / developer prompt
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
            Role::System => {
                // Inline system messages are skipped; handled via `system_prompt` param
            }

            Role::User => {
                result.push(json!({
                    "role": "user",
                    "content": [{
                        "type": "input_text",
                        "text": &msg.content
                    }]
                }));
            }

            Role::Assistant => {
                let mut output: Vec<Value> = Vec::new();

                // Text block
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

                // Tool calls → function_call items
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
                // Use the same canonical call_id as its assistant function_call.
                let normalized = normalize_responses_tool_call_id(&msg.id, allowed);
                let call_id = normalized.split('|').next().unwrap_or(&normalized);

                result.push(json!({
                    "type": "function_call_output",
                    "call_id": call_id,
                    "output": &msg.content
                }));
            }
        }
    }

    result
}

// ---------------------------------------------------------------------------
// Tool conversion
// ---------------------------------------------------------------------------

/// Convert internal `ToolDefinition` list to Responses-API tool format.
/// Mirrors `convertResponsesTools` in the TypeScript source.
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

// ---------------------------------------------------------------------------
// Stream event processing
// ---------------------------------------------------------------------------

/// Process a streaming Responses-API SSE byte stream and forward `ChatChunk`s
/// to `tx`. Mirrors `processResponsesStream` in the TypeScript source.
///
/// Each line of the stream is expected to be `data: <json>` (SSE format).
pub async fn process_responses_stream(
    response: Response,
    tx: mpsc::Sender<ChatChunk>,
    call_start: Instant,
) {
    let mut watchdog = crate::http::StreamWatchdog::new(call_start);
    let mut ttft_ms = None;
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();

    // Active tool calls: call_id -> (name, partial_args)
    let mut pending_calls: HashMap<String, (String, String)> = HashMap::new();
    // Responses argument deltas are keyed by item_id, not call_id.
    let mut item_to_call: HashMap<String, String> = HashMap::new();

    while let Some(item) = watchdog.next(&mut stream).await {
        let chunk = match item {
            Ok(chunk) => chunk,
            Err(e) => {
                let _ = tx.send(ChatChunk::failed(e)).await;
                return;
            }
        };
        buffer.push_str(&String::from_utf8_lossy(&chunk));

        // Split on double-newline (SSE event delimiter)
        while let Some(idx) = buffer.find("\n\n") {
            let chunk_text = buffer[..idx].to_owned();
            buffer = buffer[idx + 2..].to_owned();

            for line in chunk_text.lines() {
                if !line.starts_with("data:") {
                    continue;
                }
                let data = line.trim_start_matches("data:").trim();
                if data == "[DONE]" {
                    let _ = tx
                        .send(ChatChunk {
                            finish_reason: Some("unknown".to_owned()),
                            ttft_ms,
                            total_ms: Some(call_start.elapsed().as_millis() as i64),
                            ..ChatChunk::end()
                        })
                        .await;
                    return;
                }

                let Ok(event) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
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
                    ) && event.pointer("/item/type").and_then(Value::as_str)
                        == Some("function_call"))
                {
                    watchdog.progress();
                }

                match event_type {
                    // -------------------------- Output item added --------------------------
                    "response.output_item.added" => {
                        if let Some(item_obj) = event.get("item") {
                            let item_type = item_obj
                                .get("type")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            // (item_type tracking removed — only function_call needs handling)

                            if item_type == "function_call" {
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

                    // -------------------------- Text delta ---------------------------------
                    "response.output_text.delta" => {
                        let delta = event
                            .get("delta")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        if !delta.is_empty() {
                            ttft_ms.get_or_insert_with(|| call_start.elapsed().as_millis() as i64);
                            let _ = tx.send(ChatChunk::text(delta)).await;
                        }
                    }

                    // -------------------------- Refusal delta ------------------------------
                    "response.refusal.delta" => {
                        let delta = event
                            .get("delta")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        if !delta.is_empty() {
                            ttft_ms.get_or_insert_with(|| call_start.elapsed().as_millis() as i64);
                            let _ = tx.send(ChatChunk::text(delta)).await;
                        }
                    }

                    // -------------------------- Function call arguments delta --------------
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

                    // -------------------------- Output item done ---------------------------
                    "response.output_item.done" => {
                        if let Some(item_obj) = event.get("item") {
                            let item_type = item_obj
                                .get("type")
                                .and_then(Value::as_str)
                                .unwrap_or_default();

                            if item_type == "function_call" {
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
                                    let arguments = serde_json::from_str(final_args)
                                        .unwrap_or_else(|_| json!({}));
                                    // Encode as "call_id|item_id" to preserve both IDs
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

                    // -------------------------- Completion ---------------------------------
                    "response.completed" | "response.done" | "response.incomplete" => {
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
                            let input =
                                u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                            let output =
                                u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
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
                                ttft_ms,
                                total_ms: Some(call_start.elapsed().as_millis() as i64),
                                ..ChatChunk::end()
                            })
                            .await;
                        return;
                    }

                    // -------------------------- Error ------------------------------------
                    "error" => {
                        let code = event
                            .get("code")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown");
                        let msg = event
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("Unknown error");
                        let failure =
                            ProviderFailure::stream(format!("stream error {code}: {msg}"));
                        let _ = tx.send(ChatChunk::failed(failure)).await;
                        return;
                    }

                    "response.failed" => {
                        let message = event
                            .pointer("/response/error/message")
                            .and_then(Value::as_str)
                            .unwrap_or("response failed");
                        let failure = ProviderFailure::stream(format!("stream error: {message}"));
                        let _ = tx.send(ChatChunk::failed(failure)).await;
                        return;
                    }

                    // Reasoning / thinking events — forward as thinking_delta
                    "response.reasoning_summary_text.delta" => {
                        if let Some(text) = event.get("delta").and_then(Value::as_str) {
                            let _ = tx.send(ChatChunk::thinking(text.to_owned())).await;
                        }
                    }

                    _ => {} // All other events are silently ignored
                }
            }
        }
    }

    let failure = ProviderFailure::stream("stream ended before the response completed");
    let _ = tx.send(ChatChunk::failed(failure)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

    #[tokio::test]
    async fn process_responses_stream_collects_function_call_arguments_from_item_id_deltas() {
        let sse_body = concat!(
            "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_123\",\"type\":\"function_call\",\"call_id\":\"call_123\",\"name\":\"file_write\",\"arguments\":\"\"}}\n\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_123\",\"output_index\":0,\"delta\":\"{\\\"path\\\":\\\"note.md\\\",\\\"content\\\":\\\"hello\\\"}\"}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"fc_123\",\"type\":\"function_call\",\"call_id\":\"call_123\",\"name\":\"file_write\",\"arguments\":\"{\\\"path\\\":\\\"note.md\\\",\\\"content\\\":\\\"hello\\\"}\"}}\n\n",
            "data: {\"type\":\"response.completed\"}\n\n",
        )
        .to_owned();

        let url = spawn_sse_server(sse_body).await;
        let response = reqwest::Client::new().get(&url).send().await.unwrap();
        let (tx, mut rx) = mpsc::channel(8);

        process_responses_stream(response, tx, Instant::now()).await;

        let mut tool_calls = Vec::new();
        while let Some(chunk) = rx.recv().await {
            tool_calls.extend(chunk.tool_calls);
            if chunk.done {
                break;
            }
        }

        assert_eq!(tool_calls.len(), 1);
        assert_eq!(tool_calls[0].name, "file_write");
        assert_eq!(
            tool_calls[0].arguments,
            json!({
                "path": "note.md",
                "content": "hello"
            })
        );
    }
}

#[cfg(test)]
#[path = "responses_timing_tests.rs"]
mod timing_tests;

#[cfg(test)]
#[path = "responses_shared_tests.rs"]
mod id_tests;
