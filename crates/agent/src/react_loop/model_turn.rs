use std::sync::Arc;

use rushdino_common::{
    models::{Message, Role},
    AppError, Result, RichContent,
};
use rushdino_providers::{
    estimate_tokens,
    types::{ChatChunk, ChatRequest, ChatResponse, Usage},
    Provider,
};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::StreamingEvent;
use crate::{
    tracing::{LlmCall, TraceContext},
    usage_accounting::{accumulate_usage, estimate_turn_usage},
};

/// How a model reply reaches the caller: whole, or streamed as it is generated.
#[derive(Clone, Copy)]
pub(super) enum Delivery<'a> {
    Blocking,
    Streaming(&'a mpsc::Sender<StreamingEvent>),
}

/// Makes every model call of one ReAct run and keeps its usage total.
pub(super) struct ModelTurns<'a> {
    pub provider: &'a Provider,
    pub delivery: Delivery<'a>,
    pub trace_id: Option<&'a str>,
    pub trace: Option<&'a Arc<TraceContext>>,
    pub total_usage: Option<Usage>,
}

impl ModelTurns<'_> {
    /// The reply's `usage` is the provider's report, or an estimate when it sent none.
    pub async fn call(
        &mut self,
        request: ChatRequest,
        call: &LlmCall,
        messages: &[Message],
    ) -> Result<ChatResponse> {
        tracing::info!(
            trace_id = self.trace_id.unwrap_or("none"),
            context_tokens_estimate = messages
                .iter()
                .map(|m| estimate_tokens(&m.content))
                .sum::<usize>(),
            message_count = messages.len(),
            "llm_call_context_size"
        );
        let result = match self.delivery {
            Delivery::Blocking => crate::safety::guarded::chat(self.provider, request).await,
            Delivery::Streaming(events) => stream_reply(self.provider, request, events).await,
        };
        let mut response = match result {
            Ok(response) => response,
            Err(err) => {
                crate::tracing::hooks::note_llm_failure(self.trace, call, &err);
                return Err(err);
            }
        };
        let reported = response.usage.take();
        let estimated = estimate_turn_usage(messages, &response.content, &response.tool_calls);
        let usage = reported.clone().unwrap_or(estimated);
        response.usage = Some(usage.clone());
        crate::tracing::hooks::note_llm_ok(self.trace, call, &response, reported.as_ref());
        accumulate_usage(&mut self.total_usage, &usage);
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
            ..Message::new(
                Uuid::new_v4().to_string(),
                Role::Assistant,
                response.content.clone(),
            )
        });
        crate::project_checkpoint::flush(messages).await?;
        if let Delivery::Streaming(events) = self.delivery {
            let _ = events
                .send(StreamingEvent::ChatChunk(ChatChunk::end()))
                .await;
        }
        Ok(response)
    }
}

async fn stream_reply(
    provider: &Provider,
    request: ChatRequest,
    events: &mpsc::Sender<StreamingEvent>,
) -> Result<ChatResponse> {
    let buffer_text = crate::tools::bash::current_tool_execution_context().is_some_and(|context| {
        context.actor_id == "main"
            && context.delegation_depth == 0
            && context.turn == crate::caller::Turn::Main
            && context.conversation_id.as_deref() == Some("desktop")
    });
    let mut stream = crate::safety::guarded::stream_chat(provider, request).await?;
    let mut response = ChatResponse {
        content: String::new(),
        tool_calls: Vec::new(),
        rich_content: None,
        usage: None,
        finish_reason: "stop".to_owned(),
        total_ms: None,
        ttft_ms: None,
        thinking: None,
    };
    let mut emitted_text = false;
    while let Some(chunk) = stream.recv().await {
        if let Some(failure) = chunk.error {
            return Err(AppError::ProviderFailed(failure));
        }
        if !chunk.tool_calls.is_empty() {
            if emitted_text {
                emitted_text = false;
                let _ = events.send(StreamingEvent::AssistantReset).await;
            }
            response.tool_calls.extend(chunk.tool_calls);
        }
        if let Some(delta) = chunk.thinking_delta {
            response.thinking.get_or_insert_default().push_str(&delta);
            let _ = events
                .send(StreamingEvent::ChatChunk(ChatChunk::thinking(delta)))
                .await;
        }
        if !chunk.delta.is_empty() && response.tool_calls.is_empty() {
            response.content.push_str(&chunk.delta);
            if !buffer_text {
                emitted_text = true;
                let _ = events
                    .send(StreamingEvent::ChatChunk(ChatChunk::text(chunk.delta)))
                    .await;
            }
        }
        if chunk.done {
            response.usage = chunk.usage;
            response.ttft_ms = chunk.ttft_ms;
            response.total_ms = chunk.total_ms;
            break;
        }
    }
    if !response.tool_calls.is_empty() {
        response.finish_reason = "tool_calls".to_owned();
    } else if buffer_text && !response.content.is_empty() {
        let _ = events
            .send(StreamingEvent::ChatChunk(ChatChunk::text(
                response.content.clone(),
            )))
            .await;
    }
    Ok(response)
}

#[cfg(test)]
#[path = "model_turn_tests.rs"]
mod tests;
