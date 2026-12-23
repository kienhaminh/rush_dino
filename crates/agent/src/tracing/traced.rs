use rushdino_common::Result;
use rushdino_providers::{
    types::{ChatRequest, ChatResponse},
    Provider,
};
use serde_json::json;

use super::{
    context::SpanStart,
    hooks::{note_llm_call, LlmCall},
    opener::SpanOpener,
    purpose::Purpose,
    scope,
    types::SpanKind,
};

/// A cancellable provider call traced under the enclosing span, or under a new root
/// from `background` when no span encloses it.
pub async fn chat(
    provider: &Provider,
    request: ChatRequest,
    purpose: Purpose,
    background: Option<&SpanOpener>,
) -> Result<ChatResponse> {
    chat_with_context(provider, request, purpose, background, None).await
}

/// Like [`chat`], cancelling the in-flight provider call when `exec_ctx`'s run stops.
pub async fn chat_with_context(
    provider: &Provider,
    request: ChatRequest,
    purpose: Purpose,
    background: Option<&SpanOpener>,
    exec_ctx: Option<&crate::runtime_context::ToolExecutionContext>,
) -> Result<ChatResponse> {
    let (parent, owned) = match (scope::current(), background) {
        (Some(parent), _) => (Some(parent), false),
        (None, Some(opener)) => (
            Some(opener.root(SpanStart {
                attributes: Some(json!({"purpose": purpose.as_str()})),
                ..SpanStart::new(SpanKind::Request, purpose.as_str())
            })),
            true,
        ),
        (None, None) => (None, false),
    };
    let mut call = LlmCall::start(&request, purpose).with_context(&request, parent.as_ref());
    // One scheduled dream can issue requests on several provider profiles.
    if matches!(
        purpose,
        Purpose::Dreaming
            | Purpose::Heartbeat
            | Purpose::TriggerCheck
            | Purpose::GroupHearing
            | Purpose::Page
    ) {
        call.identity = Some(crate::background_model::trace_identity(
            provider,
            provider.label(),
            request.model.as_deref().unwrap_or_else(|| provider.model()),
        ));
    }
    let result = crate::runtime::interrupt_on_abort(exec_ctx, async {
        if let Some(trace) = &parent {
            trace
                .record_bot_service(&format!("provider:{}", provider.label()))
                .await;
        }
        provider.chat(request).await
    })
    .await;
    note_llm_call(parent.as_ref(), &call, &result);
    if let (Some(root), true) = (parent, owned) {
        match &result {
            Ok(_) => root.finish_ok(None),
            Err(error) => root.finish_error(Some(&error.to_string())),
        }
    }
    result
}
