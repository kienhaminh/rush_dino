use std::sync::Arc;

use rushdino_common::{
    models::Message,
    timing::{self, Stage},
    Result,
};
use rushdino_providers::{types::ChatResponse, Provider};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{
    conversation::ConversationManager,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::{assistant_runs::history_ids, persist_usage_metric_from_execution, AgentConfig},
    react_loop::{run_react_loop, StreamingEvent},
    runtime_context::ToolExecutionContext,
    tool_registry::{SessionToolContext, ToolRegistry},
    tracing::{purpose, ModelIdentity, Purpose, TraceContext, TraceStore},
    usage_metrics_store::UsageMetricsStore,
};

/// Loads persisted conversation context for `model_key`, excludes run-specific or deduplicated
/// message IDs, normalizes orphaned tool calls via `completed_tool_history`, and marks the
/// rolling cache breakpoint on the final history message.
pub(crate) async fn prepare_prior_history(
    conversation: &ConversationManager,
    conversation_id: &str,
    model_key: &str,
    excluded_ids: &[String],
) -> Result<Vec<Message>> {
    let mut messages = conversation
        .context_messages_with_policy(conversation_id, model_key, false)
        .await?;
    if !excluded_ids.is_empty() {
        messages.retain(|message| !excluded_ids.iter().any(|id| id == &message.id));
    }
    messages = crate::conversation::context_window::completed_tool_history(&messages);
    if let Some(last) = messages.last_mut() {
        last.cache_breakpoint = Some(true);
    }
    Ok(messages)
}

/// Keep the request last. Ephemeral handoffs and channel data never enter persistence IDs.
pub(crate) fn assemble_turn_messages(
    system: Message,
    history: Vec<Message>,
    request: Message,
) -> (Vec<Message>, Vec<String>) {
    let mut messages = Vec::with_capacity(history.len() + 2);
    messages.push(system);
    messages.extend(history);
    messages.push(request);
    let opening_ids = history_ids(&messages);
    (messages, opening_ids)
}

pub(crate) struct TurnExecutionInput<'a> {
    pub provider: Arc<Provider>,
    pub tool_registry: Arc<ToolRegistry>,
    pub session_ctx: Arc<SessionToolContext>,
    pub tool_context: &'a ToolExecutionContext,
    pub messages: Vec<Message>,
    pub config: &'a AgentConfig,
    pub event_tx: Option<mpsc::Sender<StreamingEvent>>,
    pub forwarder: Option<JoinHandle<()>>,
    pub effective_run_id: &'a str,
    pub tracked_run_id: Option<&'a str>,
    pub publish_run_output: bool,
    pub conversation: &'a ConversationManager,
    pub conversation_id: &'a str,
    pub opening_ids: &'a [String],
    pub usage_metrics: &'a UsageMetricsStore,
    pub metrics_identity: &'a ModelIdentity,
    pub tracer: Option<&'a TraceStore>,
    pub trace: &'a Arc<TraceContext>,
    pub trace_purpose: Option<Purpose>,
    pub user_msg_id_to_link: Option<&'a str>,
    pub attachment_hydrator: Option<&'a Arc<dyn crate::media::hydrate::AttachmentHydrator>>,
}

/// Runs the model loop, drains forwarded runtime events, commits the completed turn to the
/// conversation store before any runtime completion transition, records usage metrics, and
/// closes the turn trace.
pub(crate) async fn run_and_complete_turn(
    mut input: TurnExecutionInput<'_>,
) -> Result<ChatResponse> {
    if let Some(hydrator) = input.attachment_hydrator {
        if let Some(user_msg) =
            input.messages.iter_mut().rev().find(|m| {
                m.role == rushdino_common::models::Role::User && m.is_ephemeral != Some(true)
            })
        {
            let hydrated = hydrator
                .hydrate_user_message(input.tool_context, &input.provider, &user_msg.content)
                .await;
            user_msg.attachments.extend(hydrated.attachments);
            if !hydrated.text_notes.is_empty() {
                if !user_msg.content.is_empty() {
                    user_msg.content.push_str("\n\n");
                }
                user_msg.content.push_str(&hydrated.text_notes.join("\n\n"));
            }
        }
    }
    let model_call = Box::pin(run_react_loop(
        input.provider,
        input.tool_registry,
        input.session_ctx,
        input.tool_context,
        input.messages,
        input.config,
        input.event_tx,
        Some(input.effective_run_id),
        Some(input.trace),
    ));
    let scoped = async {
        match input.trace_purpose {
            Some(p) => purpose::within(p, model_call).await,
            None => model_call.await,
        }
    };
    let result = timing::measure("model_loop", "total", scoped).await;

    if let Err(error) = &result {
        input.trace.finish_error(Some(&error.to_string()));
    }
    if let (Some(tracer), Some(user_msg_id)) = (input.tracer, input.user_msg_id_to_link) {
        tracer
            .link_message(&input.trace.trace_id, user_msg_id, input.conversation_id)
            .await;
    }
    if let Some(forwarder) = input.forwarder {
        let _ = timing::measure("events", "drain", forwarder).await;
    }

    let (response, all_messages, _timing) = result?;
    let completion = Stage::new("completion", "total");
    let stored = input
        .conversation
        .complete_turn(
            input.conversation_id,
            TurnCompletion {
                notification_run: input.tracked_run_id,
                run_output: input
                    .publish_run_output
                    .then_some(response.content.as_str()),
                opening_ids: input.opening_ids,
                messages: &all_messages,
                transcript: TranscriptPolicy::Preserve,
            },
        )
        .await
        .inspect_err(|error| input.trace.finish_error(Some(&error.to_string())))?;

    if let Some(tracer) = input.tracer {
        for message in &stored {
            tracer
                .link_message(&input.trace.trace_id, &message.id, input.conversation_id)
                .await;
        }
    }
    persist_usage_metric_from_execution(
        input.usage_metrics,
        input.conversation_id,
        &response,
        input.metrics_identity,
    )
    .await;
    completion.finish();
    input.trace.finish_ok(Some(&response.content));
    Ok(response)
}
