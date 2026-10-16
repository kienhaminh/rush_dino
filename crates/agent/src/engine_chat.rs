use rushdino_common::{
    models::{Message, Role, DESKTOP_CONVERSATION_ID},
    AppError, Result,
};
use rushdino_providers::types::ChatResponse;

use crate::{
    background_model::BackgroundChoice,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::AgentConfig,
    engine_bootstrap::{session_title_from_id, title_from, user_message},
    react_loop::run_react_loop,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

impl crate::engine::AgentEngine {
    /// Runs the turn under `trace` when given (the caller owns its close);
    /// otherwise the turn opens and closes its own request root.
    pub async fn chat_traced(
        &self,
        conversation_id: &str,
        user_input: &str,
        trace: Option<std::sync::Arc<crate::tracing::TraceContext>>,
    ) -> Result<ChatResponse> {
        let choice = self.background.choose(user_input, None).await;
        self.chat_traced_with_choice(conversation_id, user_input, trace, choice)
            .await
    }

    pub(crate) async fn chat_traced_with_choice(
        &self,
        conversation_id: &str,
        user_input: &str,
        trace: Option<std::sync::Arc<crate::tracing::TraceContext>>,
        choice: BackgroundChoice,
    ) -> Result<ChatResponse> {
        if conversation_id == DESKTOP_CONVERSATION_ID {
            return Err(AppError::Validation(
                "the desktop conversation only accepts queued runs".to_owned(),
            ));
        }
        let title = session_title_from_id(conversation_id)
            .unwrap_or_else(|| title_from(user_input).to_owned());
        match self.conversation.get_conversation(conversation_id).await {
            Ok(existing) if existing.kind == rushdino_common::models::ConversationKind::User => {
                return Err(AppError::Validation(
                    "user conversations only accept queued runs".into(),
                ));
            }
            Ok(_) => {}
            Err(AppError::NotFound(_)) => {
                self.conversation
                    .create_agent_conversation_with_id(conversation_id, &title)
                    .await?;
            }
            Err(error) => return Err(error),
        }
        let mut messages = self
            .conversation
            .context_messages(conversation_id, &choice.model)
            .await?;

        // 1 rolling breakpoint on the last persisted history message.
        if let Some(last) = messages.last_mut() {
            last.cache_breakpoint = Some(true);
        }

        let epoch = self.conversation_epoch(conversation_id).await?;
        messages.insert(0, epoch.system_message());

        let (graph_context, memory_context) = tokio::join!(
            self.build_graph_context_message(user_input),
            self.build_memory_context_message(user_input)
        );

        let mut ephemeral_parts = Vec::new();
        if let Some(graph_message) = graph_context {
            if !graph_message.content.trim().is_empty() {
                ephemeral_parts.push(graph_message.content);
            }
        }
        if let Some(memory_message) = memory_context {
            if !memory_message.content.trim().is_empty() {
                ephemeral_parts.push(memory_message.content);
            }
        }
        if !ephemeral_parts.is_empty() {
            let mut ephem_msg = Message::new(
                uuid::Uuid::new_v4().to_string(),
                Role::User,
                ephemeral_parts.join("\n\n"),
            );
            ephem_msg.is_ephemeral = Some(true);
            messages.push(ephem_msg);
        }

        let user_msg = user_message(user_input);
        self.conversation
            .save_message(conversation_id, &user_msg)
            .await?;
        crate::tracing::scope::within(
            trace.as_ref(),
            self.maybe_ingest_message("conversation_message", &user_msg),
        )
        .await;
        messages.push(user_msg);

        let opening_ids = crate::epoch::history_ids(&messages);

        let context = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: Some(conversation_id.to_owned()),
            conversation_id: Some(conversation_id.to_owned()),
            run_id: None,
            delegation_depth: 0,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        };

        let identity = choice.trace_identity();
        let effective_config = AgentConfig {
            model_override: Some(choice.model.clone()),
            thinking_level: choice
                .effort
                .unwrap_or_else(|| self.effective_thinking_level()),
            ..self.config.clone()
        };
        let owns_trace = trace.is_none();
        let trace = trace.unwrap_or_else(|| {
            crate::tracing::TraceContext::new(
                self.tracer.clone(),
                uuid::Uuid::new_v4().to_string(),
                Some(conversation_id.to_owned()),
                identity.provider.clone(),
                identity.model.clone(),
                identity.auth_method.as_str(),
                Some(user_input),
            )
        });
        trace.bind_epoch(&epoch.id);
        let loop_result = crate::spend::ensure(
            &self.spend,
            crate::spend::Origin::Background,
            Some(conversation_id.to_owned()),
            crate::model_choice::with_provider(
                Some(choice.provider.clone()),
                with_tool_execution_context(
                    context,
                    Box::pin(run_react_loop(
                        choice.provider.clone(),
                        self.tool_registry.clone(),
                        self.session_ctx.clone(),
                        messages,
                        &effective_config,
                        None,
                        None,
                        Some(&trace),
                    )),
                ),
            ),
        )
        .await;
        match &loop_result {
            Err(err) if owns_trace => trace.finish_error(Some(&err.to_string())),
            _ => {}
        }
        let (response, all_messages, timing_records) = loop_result?;

        // Delete BOOTSTRAP.md once onboarding is complete, indicated by the presence
        // of IDENTITY.md (written by the agent during the onboarding ritual).
        // This keeps BOOTSTRAP.md injected across the full multi-turn onboarding
        // conversation rather than removing it after just the first response.
        if self.memory.read_named("IDENTITY.md").is_ok() {
            self.memory.delete_named("BOOTSTRAP.md");
        }

        let stored = self
            .complete_conversation_turn(
                conversation_id,
                TurnCompletion {
                    opening_ids: &opening_ids,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Preserve {
                        suppressed_reply: None,
                    },
                },
                true,
            )
            .await;
        let stored = match stored {
            Ok(stored) => stored,
            Err(error) => {
                if owns_trace {
                    trace.finish_error(Some(&error.to_string()));
                }
                return Err(error);
            }
        };
        for message in &stored {
            crate::tracing::scope::within(
                Some(&trace),
                self.maybe_ingest_message("conversation_message", message),
            )
            .await;
            self.tracer
                .link_message(&trace.trace_id, &message.id, conversation_id)
                .await;
        }

        // Persist tool timing records after messages are saved (message_id FK must exist first).
        for record in timing_records {
            if let Err(e) = self
                .conversation
                .save_tool_log(
                    &record.tool_call_id,
                    &rushdino_common::models::ToolCall {
                        id: record.tool_call_id.clone(),
                        name: record.tool_name.clone(),
                        arguments: record.arguments,
                    },
                    &record.result,
                    record.is_error,
                    record.duration_ms,
                    !record.is_error,
                )
                .await
            {
                tracing::warn!("failed to persist tool timing: {e}");
            }
        }

        self.persist_usage_metric(conversation_id, &response).await;
        if owns_trace {
            trace.finish_ok(Some(&response.content));
        }

        Ok(response)
    }
}
