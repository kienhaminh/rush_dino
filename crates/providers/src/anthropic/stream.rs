use std::collections::HashMap;

use serde_json::{json, Value};
use tokio::sync::mpsc;

use rushdino_common::{models::ToolCall, ProviderFailure};

use crate::types::{ChatChunk, Usage};

pub(super) fn spawn_anthropic_stream(
    tx: mpsc::Sender<ChatChunk>,
    response: reqwest::Response,
    call_start: tokio::time::Instant,
    tool_names: HashMap<String, String>,
) {
    crate::spawn_stream(tx.clone(), async move {
        let mut watchdog = crate::http::StreamWatchdog::new(call_start);
        let mut stream = response.bytes_stream();
        let mut buffer = Vec::new();

        // Accumulate streaming tool call inputs keyed by index.
        // Anthropic sends: content_block_start (type=tool_use, id, name)
        //                  content_block_delta (type=input_json_delta, partial_json)
        //                  content_block_stop
        let mut native_blocks = std::collections::BTreeMap::<u64, Value>::new();
        let mut native_inputs = HashMap::<u64, String>::new();
        let mut malformed_input = false;
        let mut pending_tools: Vec<ToolCall> = Vec::new();
        let mut tool_slots: HashMap<u64, usize> = HashMap::new();
        let mut input_tokens: u32 = 0;
        let mut output_tokens: u32 = 0;
        let mut cache_read_tokens: Option<u32> = None;
        let mut cache_write_tokens: Option<u32> = None;
        // Track time-to-first-token (ms from request sent to first text/tool delta received).
        let mut ttft_ms: Option<i64> = None;
        let mut stopped = false;
        let mut finish_reason = None;

        'events: while let Some(item) = watchdog.next(&mut stream).await {
            let chunk = match item {
                Ok(chunk) => chunk,
                Err(e) => {
                    let _ = tx.send(ChatChunk::failed(e)).await;
                    return;
                }
            };
            buffer.extend_from_slice(&chunk);

            while let Some(idx) = buffer.iter().position(|byte| *byte == b'\n') {
                let line = match std::str::from_utf8(&buffer[..idx]) {
                    Ok(line) => line.trim().to_owned(),
                    Err(_) => {
                        let _ = tx
                            .send(ChatChunk::failed(ProviderFailure::stream(
                                "invalid UTF-8 in Anthropic stream",
                            )))
                            .await;
                        return;
                    }
                };
                buffer.drain(..=idx);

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

                if (event_type == "content_block_delta"
                    && ["text", "thinking", "partial_json"].iter().any(|key| {
                        value
                            .get("delta")
                            .and_then(|delta| delta.get(key))
                            .and_then(Value::as_str)
                            .is_some_and(|text| !text.is_empty())
                    }))
                    || (event_type == "content_block_start"
                        && value.pointer("/content_block/type").and_then(Value::as_str)
                            == Some("tool_use"))
                {
                    watchdog.progress();
                }

                match event_type {
                    "error" => {
                        let message = value
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown error");
                        let failure = ProviderFailure::stream(format!("stream error: {message}"));
                        let _ = tx.send(ChatChunk::failed(failure)).await;
                        return;
                    }
                    "message_stop" => {
                        stopped = true;
                        break 'events;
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
                        if let (Some(index), Some(block)) =
                            (value["index"].as_u64(), value.get("content_block"))
                        {
                            native_blocks.insert(index, block.clone());
                        }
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
                            if let Some(index) = value.get("index").and_then(Value::as_u64) {
                                tool_slots.insert(index, pending_tools.len());
                            }
                            pending_tools.push(ToolCall {
                                id,
                                name: tool_names.get(&name).cloned().unwrap_or(name),
                                arguments: json!({}),
                            });
                        }
                    }
                    "content_block_delta" => {
                        if let Some(index) = value["index"].as_u64() {
                            if let Some(block) = native_blocks.get_mut(&index) {
                                for key in ["text", "thinking", "signature"] {
                                    if let Some(delta) = value["delta"][key].as_str() {
                                        let mut text =
                                            block[key].as_str().unwrap_or_default().to_owned();
                                        text.push_str(delta);
                                        block[key] = json!(text);
                                    }
                                }
                                if let Some(delta) = value["delta"]["partial_json"].as_str() {
                                    native_inputs.entry(index).or_default().push_str(delta);
                                }
                            }
                        }
                        let slot = value
                            .get("index")
                            .and_then(Value::as_u64)
                            .and_then(|index| tool_slots.get(&index).copied());
                        // Text delta
                        if let Some(text) = value.pointer("/delta/text").and_then(Value::as_str) {
                            // Record time-to-first-text-token (thinking deltas are excluded intentionally).
                            if ttft_ms.is_none() {
                                ttft_ms = Some(call_start.elapsed().as_millis() as i64);
                            }
                            let _ = tx.send(ChatChunk::text(text.to_owned())).await;
                        }
                        // Thinking delta (extended thinking)
                        if let Some(thinking) =
                            value.pointer("/delta/thinking").and_then(Value::as_str)
                        {
                            let _ = tx.send(ChatChunk::thinking(thinking.to_owned())).await;
                        }
                        // Tool input delta — append partial JSON string
                        if let (Some(partial), Some(slot)) = (
                            value.pointer("/delta/partial_json").and_then(Value::as_str),
                            slot,
                        ) {
                            append_tool_partial(&mut pending_tools, slot, partial);
                        }
                    }
                    "content_block_stop" => {
                        if let Some(index) = value["index"].as_u64() {
                            if let Some(input) = native_inputs.remove(&index) {
                                if let Some(block) = native_blocks.get_mut(&index) {
                                    match serde_json::from_str::<Value>(&input) {
                                        Ok(input) => block["input"] = input,
                                        Err(_) => malformed_input = true,
                                    }
                                }
                            }
                        }
                        let tool = value
                            .get("index")
                            .and_then(Value::as_u64)
                            .and_then(|index| tool_slots.get(&index))
                            .and_then(|slot| pending_tools.get_mut(*slot));
                        if let Some(tool) = tool {
                            if let Some(raw) = tool.arguments.as_str() {
                                if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
                                    tool.arguments = parsed;
                                }
                            }
                        }
                    }
                    "message_delta" => {
                        if let Some(reason) =
                            value.pointer("/delta/stop_reason").and_then(Value::as_str)
                        {
                            finish_reason = Some(reason.to_owned());
                        }
                        // Anthropic sends output_tokens in message_delta.usage
                        if let Some(u) = value.get("usage") {
                            output_tokens +=
                                u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                        }
                        // Emit accumulated tool calls once the message is finishing.
                        if !pending_tools.is_empty() {
                            tool_slots.clear();
                            let calls = std::mem::take(&mut pending_tools);
                            let _ = tx.send(ChatChunk::calls(calls)).await;
                        }
                    }
                    _ => {}
                }
            }
        }

        if !stopped {
            let failure = ProviderFailure::stream("stream ended before message_stop");
            let _ = tx.send(ChatChunk::failed(failure)).await;
            return;
        }

        if malformed_input && finish_reason.as_deref() != Some("max_tokens") {
            let _ = tx
                .send(ChatChunk::failed(ProviderFailure::stream(
                    "invalid Anthropic tool input",
                )))
                .await;
            return;
        }
        if finish_reason.as_deref() == Some("max_tokens") {
            native_blocks.retain(|_, block| block["type"] != "tool_use");
        }

        // Flush any remaining tool calls in case message_delta was not received.
        if !pending_tools.is_empty() {
            let _ = tx.send(ChatChunk::calls(pending_tools)).await;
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
                anthropic_content: Some(native_blocks.into_values().collect()),
                usage: final_usage,
                finish_reason,
                total_ms: Some(call_start.elapsed().as_millis() as i64),
                ttft_ms,
                ..ChatChunk::end()
            })
            .await;
    });
}

/// Appends `partial` JSON to the tool call at `slot` in `pending_tools`.
pub(super) fn append_tool_partial(pending_tools: &mut [ToolCall], slot: usize, partial: &str) {
    if let Some(tool) = pending_tools.get_mut(slot) {
        if let Some(s) = tool.arguments.as_str() {
            tool.arguments = serde_json::json!(format!("{s}{partial}"));
        } else {
            tool.arguments = serde_json::json!(partial);
        }
    }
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

pub(super) fn parse_anthropic_usage(payload: &Value) -> Option<Usage> {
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
