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
    pub(super) reported_usage: Option<Usage>,
    pub(super) reported_usage_complete: bool,
    pub(super) token_budget: Option<TokenBudget>,
    /// The caller reserved the complete run's spend before entering ReAct.
    pub(super) pre_reserved_spend: bool,
}

/// Enforces a total token ceiling across one ReAct run. Estimates are used to
/// stop work safely; only complete provider-reported usage is returned to the
/// caller for settlement.
pub(super) struct TokenBudget {
    limit: u64,
    consumed: u64,
}

impl TokenBudget {
    pub fn new(limit: u64) -> Self {
        Self { limit, consumed: 0 }
    }

    fn prepare(&self, request: &mut ChatRequest) -> Result<u64> {
        let prompt_tokens = estimate_request_tokens(request);
        let remaining = self.limit.saturating_sub(self.consumed);
        if prompt_tokens >= remaining {
            return Err(token_limit_reached());
        }
        let available_completion = remaining - prompt_tokens;
        let max_tokens = request
            .max_tokens
            .unwrap_or(8_192)
            .min(available_completion.min(u64::from(u32::MAX)) as u32);
        if max_tokens == 0 {
            return Err(token_limit_reached());
        }
        request.max_tokens = Some(max_tokens);
        Ok(prompt_tokens)
    }

    fn record(
        &mut self,
        prompt_estimate: u64,
        estimated: &Usage,
        reported: Option<&Usage>,
    ) -> Result<()> {
        let prompt_tokens = reported
            .map(|usage| u64::from(usage.prompt_tokens).max(prompt_estimate))
            .unwrap_or(prompt_estimate);
        let completion_tokens = reported
            .map(|usage| u64::from(usage.completion_tokens))
            .unwrap_or_else(|| u64::from(estimated.completion_tokens));
        self.consumed = self
            .consumed
            .saturating_add(prompt_tokens)
            .saturating_add(completion_tokens);
        if self.consumed > self.limit {
            return Err(token_limit_reached());
        }
        Ok(())
    }
}

fn token_limit_reached() -> AppError {
    AppError::BudgetExceeded("workflow session token limit reached".to_owned())
}

fn estimate_request_tokens(request: &ChatRequest) -> u64 {
    let messages = serde_json::to_string(&request.messages).unwrap_or_default();
    let tools = serde_json::to_string(&request.tools).unwrap_or_default();
    rushdino_providers::estimate_tokens(&messages)
        .saturating_add(rushdino_providers::estimate_tokens(&tools)) as u64
}

impl ModelTurns<'_> {
    /// The reply's `usage` is the provider's report, or an estimate when it sent none.
    pub async fn call(
        &mut self,
        mut request: ChatRequest,
        call: &LlmCall,
        messages: &[Message],
    ) -> Result<ChatResponse> {
        let prompt_estimate = match self.token_budget.as_ref() {
            Some(budget) => Some(budget.prepare(&mut request)?),
            None => None,
        };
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
            Delivery::Blocking if self.pre_reserved_spend => {
                crate::spend::pre_reserved_chat(self.provider, request).await
            }
            Delivery::Blocking => crate::spend::chat(self.provider, request).await,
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
        if let Some(budget) = self.token_budget.as_mut() {
            budget.record(
                prompt_estimate.unwrap_or_default(),
                &estimated,
                reported.as_ref(),
            )?;
        }
        if let Some(reported) = &reported {
            accumulate_usage(&mut self.reported_usage, reported);
        } else {
            self.reported_usage_complete = false;
        }
        let usage = reported.clone().unwrap_or(estimated);
        response.usage = Some(usage.clone());
        crate::tracing::hooks::note_llm_ok(self.trace, call, &response, reported.as_ref());
        accumulate_usage(&mut self.total_usage, &usage);
        Ok(response)
    }

    pub fn reported_usage(&self) -> Option<(u64, u64)> {
        self.reported_usage_complete
            .then_some(self.reported_usage.as_ref())
            .flatten()
            .map(|usage| {
                (
                    u64::from(usage.prompt_tokens),
                    u64::from(usage.completion_tokens),
                )
            })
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

/// Text that arrives before a tool call is retracted with `AssistantReset`.
async fn stream_reply(
    provider: &Provider,
    request: ChatRequest,
    events: &mpsc::Sender<StreamingEvent>,
) -> Result<ChatResponse> {
    let mut stream = crate::spend::stream_chat(provider, request).await?;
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
                response.content.clear();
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
            emitted_text = true;
            response.content.push_str(&chunk.delta);
            let _ = events
                .send(StreamingEvent::ChatChunk(ChatChunk::text(chunk.delta)))
                .await;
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
    }
    Ok(response)
}
