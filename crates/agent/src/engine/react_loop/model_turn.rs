use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rushdino_common::{
    models::{Message, Role},
    rich_content::{render_blocks_as_plain_text, RichContentBlock},
    AppError, ProviderFailure, Result, RichContent,
};
use rushdino_providers::{
    types::{ChatChunk, ChatRequest, ChatResponse, Usage},
    Provider,
};
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::{
    react_loop::StreamingEvent,
    runtime_context::ToolExecutionContext,
    tracing::{LlmCall, TraceContext},
    usage_accounting::{accumulate_usage, estimate_turn_usage},
};

const STREAM_COALESCE_INTERVAL: Duration = Duration::from_millis(24);
const STREAM_COALESCE_BYTES: usize = 32;

/// Makes every model call of one ReAct run and keeps its usage total.
pub(super) struct ModelTurns<'a> {
    pub provider: &'a Provider,
    pub exec_ctx: &'a ToolExecutionContext,
    pub trace_id: Option<&'a str>,
    pub trace: Option<&'a Arc<TraceContext>>,
    pub total_usage: Option<Usage>,
    pub event_tx: Option<&'a mpsc::Sender<StreamingEvent>>,
    /// The run's latest `send_user` message.
    pub sent_reply: SentReply,
}

/// The run's latest `send_user` message, shared with the CLI tool bridge.
pub(crate) type SentReply = Arc<Mutex<Option<SentMessage>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SentMessage {
    text: String,
    /// The bot marked it as its final answer (`final: true`).
    is_final: bool,
    board_owned: bool,
}

/// Records a `send_user` message that went out.
pub(crate) fn note_send_user(sent: &SentReply, arguments: &Value) {
    if let Some(text) = arguments["text"].as_str() {
        let mut latest = sent.lock().unwrap_or_else(|e| e.into_inner());
        if latest.as_ref().is_some_and(|s| s.is_final) {
            return;
        }
        *latest = Some(SentMessage {
            board_owned: false,
            text: text.trim().to_owned(),
            is_final: is_final_send(arguments),
        });
    }
}

pub(crate) fn suppress_board_draft(sent: &SentReply) {
    *sent.lock().unwrap_or_else(|e| e.into_inner()) = Some(SentMessage {
        text: String::new(),
        is_final: true,
        board_owned: true,
    });
}

/// Whether `send_user` arguments mark the bot's final answer.
pub(crate) fn is_final_send(arguments: &Value) -> bool {
    arguments["final"].as_bool() == Some(true)
}

pub(crate) fn forget_sent_reply(sent: &SentReply) {
    // Steering invalidates the current draft, but cannot revoke a committed assignment.
    let mut latest = sent.lock().unwrap_or_else(|e| e.into_inner());
    if !latest.as_ref().is_some_and(|s| s.board_owned) {
        *latest = None;
    }
}

/// Whether closing `text` adds no message: it is empty, the bot already sent its final answer,
/// or it is exactly the message it just sent.
fn closing_text_is_silent(sent: Option<&SentMessage>, text: &str) -> bool {
    let text = text.trim();
    text.is_empty() || sent.is_some_and(|sent| sent.is_final || sent.text == text)
}

/// Whether `text` is a prefix of `[NO_REPLY]` (case-insensitive), so it is held back until it
/// diverges.
fn is_no_reply_prefix(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && trimmed.len() <= crate::channel_turn::NO_REPLY.len()
        && crate::channel_turn::NO_REPLY
            .as_bytes()
            .starts_with(trimmed.to_ascii_uppercase().as_bytes())
}

/// Whether streamed `text` may still turn out silent, so it is held back for now.
fn may_be_silent(sent: Option<&SentMessage>, text: &str) -> bool {
    let text = text.trim_start();
    text.trim().is_empty()
        || is_no_reply_prefix(text)
        || sent.is_some_and(|sent| sent.is_final || sent.text.starts_with(text))
}

fn current_sent_reply(sent: &SentReply) -> Option<SentMessage> {
    sent.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

impl ModelTurns<'_> {
    /// The reply's `usage` is the provider's report, or an estimate when it sent none.
    pub async fn call(&mut self, request: ChatRequest, call: &LlmCall) -> Result<ChatResponse> {
        tracing::info!(
            trace_id = self.trace_id.unwrap_or("none"),
            context_tokens_estimate = request
                .messages
                .iter()
                .map(crate::compaction::estimate_message_tokens)
                .sum::<usize>(),
            message_count = request.messages.len(),
            "llm_call_context_size"
        );
        let prompt_tokens = estimate_turn_usage(&request.messages, "", &[]).prompt_tokens;
        let event_tx = self.event_tx;
        let sent_reply = Arc::clone(&self.sent_reply);
        let result = rushdino_common::timing::measure(
            "provider",
            "call",
            crate::runtime::interrupt_on_abort(Some(self.exec_ctx), async {
                if let Some(trace) = self.trace {
                    trace
                        .record_bot_service(&format!("provider:{}", self.provider.label()))
                        .await;
                }
                let stream = self.provider.stream_chat(request).await?;
                collect_and_stream_chunks(stream, event_tx, &sent_reply).await
            }),
        )
        .await;
        let mut response = match result {
            Ok(response) => response,
            Err(err) => {
                crate::tracing::hooks::note_llm_failure(self.trace, call, &err);
                return Err(err);
            }
        };
        let accounting = rushdino_common::timing::Stage::new("provider", "accounting");
        let reported = response.usage.take();
        let mut estimated = estimate_turn_usage(&[], &response.content, &response.tool_calls);
        estimated.prompt_tokens = prompt_tokens;
        estimated.total_tokens = prompt_tokens.saturating_add(estimated.completion_tokens);
        let usage = reported.clone().unwrap_or(estimated);
        response.usage = Some(usage.clone());
        crate::tracing::hooks::note_llm_ok(self.trace, call, &response, reported.as_ref());
        accumulate_usage(&mut self.total_usage, &usage);
        accounting.finish();
        Ok(response)
    }

    /// Records the final reply as the run's last assistant message.
    pub async fn conclude(
        &self,
        mut response: ChatResponse,
        presented: Option<RichContent>,
        ui_widgets: Vec<RichContentBlock>,
        messages: &mut Vec<Message>,
    ) -> Result<ChatResponse> {
        // Closing text is the reply unless it adds nothing; then the sent message stands.
        if let Some(correction) =
            crate::action_review::unconfirmed_memory(self.exec_ctx, &response.content)
        {
            response.content = correction.to_owned();
        }
        let sent = current_sent_reply(&self.sent_reply);
        let mut rich_content = match presented {
            Some(presented)
                if !sent.as_ref().is_some_and(|s| s.board_owned)
                    && closing_text_is_silent(sent.as_ref(), &response.content) =>
            {
                presented
            }
            _ => RichContent::from_markdown(response.content.clone()),
        };
        let extra_widgets: Vec<RichContentBlock> = ui_widgets
            .into_iter()
            .filter(|widget| {
                let Some(id) = widget_id(widget) else {
                    return true;
                };
                !rich_content
                    .blocks
                    .iter()
                    .any(|existing| widget_id(existing) == Some(id))
            })
            .collect();
        if !extra_widgets.is_empty() {
            let widget_summary = render_blocks_as_plain_text(&extra_widgets);
            if rich_content.fallback_text.trim().is_empty() {
                rich_content.fallback_text = widget_summary;
                rich_content.blocks = extra_widgets;
            } else {
                if !widget_summary.is_empty() {
                    rich_content.fallback_text.push_str("\n\n");
                    rich_content.fallback_text.push_str(&widget_summary);
                }
                rich_content.blocks.extend(extra_widgets);
            }
        }
        if !crate::channel_turn::serves_telegram(self.exec_ctx) {
            self.exec_ctx.source_reads.cite(&mut rich_content);
        }
        // A group reads Markdown, and its messages keep only this text.
        let in_group = self
            .exec_ctx
            .conversation_id
            .as_deref()
            .is_some_and(|id| crate::groups::wakes::group_of_conversation(id).is_some());
        response.content = if in_group {
            rich_content.markdown()
        } else {
            rich_content.fallback_text.clone()
        };
        // Internal exchanges may finish silently.
        let is_silent = !in_group
            && self.exec_ctx.turn == crate::caller::TurnAuthority::Agent
            && self.exec_ctx.loop_id.is_none()
            && !crate::channel_turn::serves_telegram(self.exec_ctx)
            && response
                .content
                .trim()
                .eq_ignore_ascii_case(crate::channel_turn::NO_REPLY);
        if is_silent {
            response.content.clear();
            rich_content = RichContent::plain_text("");
        }
        response.rich_content = Some(rich_content);
        response.usage = self.total_usage.clone();
        messages.push(Message {
            is_ephemeral: is_silent.then_some(true),
            rich_content: response.rich_content.clone(),
            thinking: response.thinking.clone(),
            anthropic_content: response.anthropic_content.clone(),
            ..Message::new(
                Uuid::new_v4().to_string(),
                Role::Assistant,
                response.content.clone(),
            )
        });
        Ok(response)
    }
}

async fn flush_pending_deltas(
    event_tx: Option<&mpsc::Sender<StreamingEvent>>,
    pending_thinking: &mut String,
    pending_text: &mut String,
    last_flush: &mut Instant,
) {
    if let Some(tx) = event_tx {
        if !pending_thinking.is_empty() {
            let thinking = std::mem::take(pending_thinking);
            let _ = tx.send(StreamingEvent::ThinkingDelta { thinking }).await;
        }
        if !pending_text.is_empty() {
            let text = std::mem::take(pending_text);
            let _ = tx.send(StreamingEvent::TextDelta { text }).await;
        }
    } else {
        pending_thinking.clear();
        pending_text.clear();
    }
    *last_flush = Instant::now();
}

async fn collect_and_stream_chunks(
    mut stream: mpsc::Receiver<ChatChunk>,
    event_tx: Option<&mpsc::Sender<StreamingEvent>>,
    sent_reply: &SentReply,
) -> Result<ChatResponse> {
    let mut response = ChatResponse {
        content: String::new(),
        tool_calls: Vec::new(),
        rich_content: None,
        usage: None,
        finish_reason: "stop".to_owned(),
        total_ms: None,
        ttft_ms: None,
        thinking: None,
        anthropic_content: None,
    };
    let mut saw_tool_calls = false;
    let mut pending_text = String::new();
    let mut pending_thinking = String::new();
    // Text is held back while it may add no message (see `may_be_silent`).
    let mut seen_sent = current_sent_reply(sent_reply);
    let mut text_so_far = String::new();
    let mut holding = true;
    let mut aside = String::new();
    // Pre-expire so the very first token flushes immediately for minimum perceived TTFT.
    let mut last_flush = Instant::now() - STREAM_COALESCE_INTERVAL;

    while let Some(chunk) = stream.recv().await {
        if let Some(error) = chunk.error {
            return Err(AppError::ProviderFailed(error));
        }

        let chunk_has_tool_call = !chunk.tool_calls.is_empty()
            || chunk.anthropic_content.as_ref().is_some_and(|blocks| {
                blocks
                    .iter()
                    .any(|b| b.get("type").and_then(|v| v.as_str()) == Some("tool_use"))
            });

        if chunk.was_aside {
            // The draft keeps nothing of it either; what follows starts over.
            aside = std::mem::take(&mut response.content);
            text_so_far.clear();
            pending_text.clear();
            holding = true;
            if let Some(tx) = event_tx {
                let _ = tx.send(StreamingEvent::DraftReset).await;
            }
        }
        response.content.push_str(&chunk.delta);
        response.tool_calls.extend(chunk.tool_calls);
        if let Some(delta) = &chunk.thinking_delta {
            response.thinking.get_or_insert_default().push_str(delta);
        }
        if let Some(blocks) = chunk.anthropic_content {
            response
                .anthropic_content
                .get_or_insert_default()
                .extend(blocks);
        }
        if chunk.usage.is_some() {
            response.usage = chunk.usage;
        }
        if let Some(reason) = chunk.finish_reason {
            response.finish_reason = reason;
        }

        if chunk_has_tool_call && !saw_tool_calls {
            saw_tool_calls = true;
            pending_text.clear();
            pending_thinking.clear();
            if let Some(tx) = event_tx {
                let _ = tx.send(StreamingEvent::DraftReset).await;
            }
        }

        if !saw_tool_calls {
            if !chunk.delta.is_empty() {
                let sent = current_sent_reply(sent_reply);
                if sent != seen_sent {
                    // A message went out mid-stream (CLI tools): compare from here on.
                    seen_sent = sent;
                    text_so_far.clear();
                    pending_text.clear();
                    holding = true;
                }
                text_so_far.push_str(&chunk.delta);
                if !holding {
                    pending_text.push_str(&chunk.delta);
                } else if !may_be_silent(seen_sent.as_ref(), &text_so_far) {
                    holding = false;
                    pending_text.push_str(&text_so_far);
                }
            }
            if let Some(delta) = chunk.thinking_delta {
                if !delta.is_empty() {
                    pending_thinking.push_str(&delta);
                }
            }
            let pending_bytes = pending_text.len() + pending_thinking.len();
            if pending_bytes > 0
                && (chunk.done
                    || pending_bytes >= STREAM_COALESCE_BYTES
                    || last_flush.elapsed() >= STREAM_COALESCE_INTERVAL)
            {
                flush_pending_deltas(
                    event_tx,
                    &mut pending_thinking,
                    &mut pending_text,
                    &mut last_flush,
                )
                .await;
            }
        }

        if chunk.done {
            // A bot that said everything beside its last tool call has answered.
            if response.content.trim().is_empty() && current_sent_reply(sent_reply).is_none() {
                response.content = aside;
            }
            response.total_ms = chunk.total_ms;
            response.ttft_ms = chunk.ttft_ms;
            return Ok(response);
        }
    }

    Err(AppError::ProviderFailed(ProviderFailure::stream(
        "stream ended before the response finished",
    )))
}

fn widget_id(block: &RichContentBlock) -> Option<&str> {
    match block {
        RichContentBlock::UiWidget { id, .. } => Some(id.as_str()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "model_turn_tests.rs"]
mod tests;

#[test]
fn steering_preserves_board_delivery() {
    let sent = SentReply::default();
    suppress_board_draft(&sent);
    forget_sent_reply(&sent);
    note_send_user(&sent, &serde_json::json!({"text":"progress"}));
    assert!(may_be_silent(
        current_sent_reply(&sent).as_ref(),
        "competing answer"
    ));
}
