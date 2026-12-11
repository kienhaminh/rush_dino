use std::collections::HashMap;

use reqwest::Response;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use rushdino_common::{models::ToolCall, ProviderFailure};

use crate::types::{ChatChunk, Usage};

/// Reads a `/chat/completions` SSE `response` into `tx`, ending with usage and timings.
pub(super) async fn process_completions_stream(
    response: Response,
    tx: mpsc::Sender<ChatChunk>,
    call_start: Instant,
) {
    let mut watchdog = crate::http::StreamWatchdog::new(call_start);
    let mut stream = response.bytes_stream();
    let mut buffer = crate::http::SseLineBuffer::default();
    // Pending tool calls in stream order, accumulating arguments across deltas:
    // (call_id, name, partial_args)
    let mut pending_calls: Vec<(String, String, String)> = Vec::new();
    // Maps stream index -> call_id so argument deltas (which have empty call_id) can find
    // the correct pending entry that was keyed by call_id on the first chunk.
    let mut index_to_id: HashMap<String, String> = HashMap::new();
    // Usage captured from the usage SSE event (sent by OpenAI before [DONE] when include_usage=true)
    let mut pending_usage: Option<Usage> = None;
    // Track time-to-first-token (ms from request sent to first text delta received).
    let mut ttft_ms: Option<i64> = None;

    let mut finish_reason: Option<String> = None;
    while let Some(item) = watchdog.next(&mut stream).await {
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
                let _ = tx
                    .send(ChatChunk {
                        usage: pending_usage,
                        finish_reason: Some(finish_reason.unwrap_or_else(|| "unknown".to_owned())),
                        total_ms: Some(call_start.elapsed().as_millis() as i64),
                        ttft_ms,
                        ..ChatChunk::end()
                    })
                    .await;
                return;
            }

            let Ok(value) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            if let Some(error) = value.get("error") {
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .map_or_else(|| error.to_string(), str::to_owned);
                let failure = ProviderFailure::stream(format!("stream error: {message}"));
                let _ = tx.send(ChatChunk::failed(failure)).await;
                return;
            }
            if let Some(reason) = value
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
            {
                watchdog.progress();
                finish_reason = Some(reason.to_owned());
            }

            if value.pointer("/choices/0/delta").is_some_and(|delta| {
                ["content", "reasoning_content", "reasoning"]
                    .iter()
                    .any(|key| {
                        delta
                            .get(key)
                            .and_then(Value::as_str)
                            .is_some_and(|text| !text.is_empty())
                    })
                    || delta
                        .get("tool_calls")
                        .and_then(Value::as_array)
                        .is_some_and(|calls| {
                            calls.iter().any(|call| {
                                ["/id", "/function/name", "/function/arguments"].iter().any(
                                    |path| {
                                        call.pointer(path)
                                            .and_then(Value::as_str)
                                            .is_some_and(|text| !text.is_empty())
                                    },
                                )
                            })
                        })
            }) {
                watchdog.progress();
            }

            // Usage event: OpenAI sends a chunk with empty choices[] and a usage field
            // when stream_options.include_usage=true. Capture it before the [DONE] event.
            if value.pointer("/choices/0").is_none() {
                if let Some(u) = value.get("usage") {
                    let prompt = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let completion = u
                        .get("completion_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as u32;
                    let total = u.get("total_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    pending_usage = Some(Usage {
                        prompt_tokens: prompt,
                        completion_tokens: completion,
                        total_tokens: total,
                        cache_read_tokens: u
                            .pointer("/prompt_tokens_details/cached_tokens")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32),
                        ..Usage::default()
                    });
                }
                continue;
            }

            // Text delta
            let delta_text = value
                .pointer("/choices/0/delta/content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();

            // Tool call deltas
            let mut finished_tool_calls: Vec<ToolCall> = Vec::new();

            if let Some(Value::Array(tool_calls)) = value.pointer("/choices/0/delta/tool_calls") {
                for tc in tool_calls {
                    let call_id = tc
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let fn_name = tc
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let fn_args_delta = tc
                        .pointer("/function/arguments")
                        .and_then(Value::as_str)
                        .unwrap_or_default();

                    let index_str = tc
                        .get("index")
                        .and_then(Value::as_u64)
                        .map(|i| i.to_string())
                        .unwrap_or_else(|| "0".to_owned());

                    if !call_id.is_empty() {
                        // First chunk for this tool call: register call_id and index mapping.
                        index_to_id.insert(index_str.clone(), call_id.clone());
                        if !pending_calls.iter().any(|(id, ..)| *id == call_id) {
                            pending_calls.push((call_id.clone(), fn_name.clone(), String::new()));
                        }
                    }

                    // Resolve the key: prefer call_id directly, otherwise look up via index.
                    let key = if !call_id.is_empty() {
                        call_id.clone()
                    } else {
                        index_to_id.get(&index_str).cloned().unwrap_or(index_str)
                    };

                    if let Some(entry) = pending_calls.iter_mut().find(|(id, ..)| *id == key) {
                        if !fn_name.is_empty() {
                            entry.1 = fn_name.clone();
                        }
                        entry.2.push_str(fn_args_delta);
                    } else if !key.is_empty() {
                        pending_calls.push((key, fn_name, fn_args_delta.to_owned()));
                    }
                }
            }

            // Check finish_reason: if tool_calls, finalise pending
            let current_finish_reason = value
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
                .unwrap_or_default();

            if current_finish_reason == "tool_calls" {
                // Provider ids can be missing or repeat across responses, and
                // RushDino keys stored tool messages by id.
                for (id, name, args_str) in pending_calls.drain(..) {
                    let arguments = serde_json::from_str(&args_str).unwrap_or_else(|_| json!({}));
                    let suffix = uuid::Uuid::new_v4().simple().to_string();
                    finished_tool_calls.push(ToolCall {
                        id: format!("{id}_{}", &suffix[..12]),
                        name,
                        arguments,
                    });
                }
            }

            if !delta_text.is_empty() || !finished_tool_calls.is_empty() {
                // Record time-to-first-token on the first non-empty text delta.
                if ttft_ms.is_none() && !delta_text.is_empty() {
                    ttft_ms = Some(call_start.elapsed().as_millis() as i64);
                }
                let _ = tx
                    .send(ChatChunk {
                        delta: delta_text,
                        ..ChatChunk::calls(finished_tool_calls)
                    })
                    .await;
            }

            // Don't return early on finish_reason=="stop": OpenAI sends a usage event
            // AFTER this chunk but BEFORE [DONE] when include_usage=true. Let [DONE]
            // be the terminator so we always capture usage.
        }
        buffer.compact();
    }

    if finish_reason.is_none() {
        let failure = ProviderFailure::stream("stream ended before the response finished");
        let _ = tx.send(ChatChunk::failed(failure)).await;
        return;
    }
    let _ = tx
        .send(ChatChunk {
            usage: pending_usage,
            finish_reason,
            total_ms: Some(call_start.elapsed().as_millis() as i64),
            ttft_ms,
            ..ChatChunk::end()
        })
        .await;
}
