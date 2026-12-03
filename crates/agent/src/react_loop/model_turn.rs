use std::sync::Arc;

use rushdino_common::{
    models::{Message, Role},
    Result, RichContent,
};
use rushdino_providers::{
    types::{ChatRequest, ChatResponse, Usage},
    Provider,
};
use uuid::Uuid;

use crate::{
    runtime_context::ToolExecutionContext,
    tracing::{LlmCall, TraceContext},
    usage_accounting::{accumulate_usage, estimate_turn_usage},
};

/// Makes every model call of one ReAct run and keeps its usage total.
pub(super) struct ModelTurns<'a> {
    pub provider: &'a Provider,
    pub exec_ctx: &'a ToolExecutionContext,
    pub trace_id: Option<&'a str>,
    pub trace: Option<&'a Arc<TraceContext>>,
    pub total_usage: Option<Usage>,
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
        let result = rushdino_common::timing::measure(
            "provider",
            "call",
            crate::runtime::interrupt_on_abort(Some(self.exec_ctx), self.provider.chat(request)),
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

#[cfg(test)]
#[path = "model_turn_tests.rs"]
mod tests;
