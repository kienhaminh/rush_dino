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

const BOARD_ACK: &str = "Board ⏳";

#[path = "board_sources.rs"]
mod board_sources;

impl crate::runtime::AgentRuntime {
    /// Every bot turn must own a running record in the target conversation.
    /// Check before attachment hydration, tool access or the first provider call.
    pub(crate) async fn execute_turn(
        &self,
        mut input: TurnExecutionInput<'_>,
    ) -> Result<ChatResponse> {
        let ctx = input.tool_context;
        let run_id = ctx
            .run_id
            .as_deref()
            .ok_or_else(|| rushdino_common::AppError::Validation("Missing run ID".into()))?;
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM runtime_runs
            WHERE id=? AND conversation_id=? AND state='running' AND abort_requested=0)",
        )
        .bind(run_id)
        .bind(input.conversation_id)
        .fetch_one(self.database_pool().as_ref())
        .await?;
        if !active
            || ctx.actor_id.is_empty()
            || ctx.conversation_id.as_deref() != Some(input.conversation_id)
        {
            let error = rushdino_common::AppError::Conflict(
                "Run is no longer active in this conversation".into(),
            );
            input.trace.finish_error(Some(&error.to_string()));
            return Err(error);
        }
        if let Some(hydrator) = input.attachment_hydrator {
            if let Some(user_msg) = input.messages.iter_mut().rev().find(|m| {
                m.role == rushdino_common::models::Role::User && m.is_ephemeral != Some(true)
            }) {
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
            Some(run_id),
            Some(input.trace),
        ));
        let scoped = async {
            match input.trace_purpose {
                Some(p) => purpose::within(p, model_call).await,
                None => model_call.await,
            }
        };
        let result = timing::measure("model_loop", "total", scoped).await;

        // Once delegation commits, retrying the source prompt could create another answer.
        let result = match result {
            Err(
                error @ (rushdino_common::AppError::Agent(_)
                | rushdino_common::AppError::Provider(_)
                | rushdino_common::AppError::ProviderFailed(_)),
            ) if crate::tasks::TaskStore::new(self.database_pool())
                .has_task_reply(run_id)
                .await? =>
            {
                crate::runtime::check_active_execution(Some(ctx)).await?;
                tracing::warn!(%run_id, code=error.error_code(), "model loop stopped after Board admission");
                let content = BOARD_ACK.to_owned();
                let receipt = Message::new(
                    uuid::Uuid::new_v4().to_string(),
                    rushdino_common::models::Role::Assistant,
                    content.clone(),
                );
                Ok((
                    ChatResponse {
                        content,
                        tool_calls: vec![],
                        rich_content: None,
                        usage: None,
                        finish_reason: "stop".into(),
                        total_ms: None,
                        ttft_ms: None,
                        thinking: None,
                        anthropic_content: None,
                    },
                    vec![receipt],
                    vec![],
                ))
            }
            other => other,
        };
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

        let (mut response, mut all_messages, timing) = result?;
        let mut board_draft = None;
        // A task owning delivery must not compete with its source turn (including CLI providers).
        // Keep tool history and any explicit progress already delivered to the operator.
        if timing
            .iter()
            .any(|r| !r.is_error && crate::tools::tasks::starts_work(&r.tool_name, &r.arguments))
            && crate::tasks::TaskStore::new(self.database_pool())
                .has_task_reply(run_id)
                .await?
        {
            let count = timing
                .iter()
                .filter(|r| {
                    !r.is_error && crate::tools::tasks::starts_work(&r.tool_name, &r.arguments)
                })
                .count();
            let receipt = format!("Board · {count} ⏳");
            let draft = super::task_runtime::task_result_text(
                &response.content,
                response.rich_content.as_ref(),
            );
            board_draft = board_sources::private_draft(draft, &timing);
            response.content = receipt.clone();
            response.rich_content = None;
            response.anthropic_content = None;
            response.thinking = None;
            response.tool_calls.clear();
            if let Some(last) = all_messages.last_mut().filter(|m| {
                m.role == rushdino_common::models::Role::Assistant && m.tool_calls.is_none()
            }) {
                *last = Message::new(last.id.clone(), last.role.clone(), receipt);
            }
        }
        let completion = Stage::new("completion", "total");
        let stored = input
            .conversation
            .complete_turn(
                input.conversation_id,
                TurnCompletion {
                    notification_run: Some(run_id),
                    board_draft: board_draft.as_deref(),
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
}
