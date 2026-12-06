use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use rushdino_common::{
    models::{Message, Role},
    AppError, ProviderFailure, Result, RichContent,
};
use rushdino_providers::{
    types::{ChatChunk, ChatRequest, ChatResponse, Usage},
    Provider,
};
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
    /// Set once `send_user` has published this run's answer. The final reply is then that
    /// message (see `conclude`), so the model's own text from here on is not streamed: shown
    /// live it would replay the answer under the sent message and then vanish.
    pub reply_sent: Arc<AtomicBool>,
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
        let reply_sent = Arc::clone(&self.reply_sent);
        let result = rushdino_common::timing::measure(
            "provider",
            "call",
            crate::runtime::interrupt_on_abort(Some(self.exec_ctx), async {
                let stream = self.provider.stream_chat(request).await?;
                collect_and_stream_chunks(stream, event_tx, &reply_sent).await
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
        messages: &mut Vec<Message>,
    ) -> Result<ChatResponse> {
        let rich_content =
            presented.unwrap_or_else(|| RichContent::from_markdown(response.content.clone()));
        response.content = rich_content.fallback_text.clone();
        response.rich_content = Some(rich_content);
        response.usage = self.total_usage.clone();
        messages.push(Message {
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
    reply_sent: &AtomicBool,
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
            if reply_sent.load(Ordering::Acquire) {
                pending_text.clear();
            } else if !chunk.delta.is_empty() {
                pending_text.push_str(&chunk.delta);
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
            response.total_ms = chunk.total_ms;
            response.ttft_ms = chunk.ttft_ms;
            return Ok(response);
        }
    }

    Err(AppError::ProviderFailed(ProviderFailure::stream(
        "stream ended before the response finished",
    )))
}

#[cfg(test)]
#[path = "model_turn_tests.rs"]
mod tests;
