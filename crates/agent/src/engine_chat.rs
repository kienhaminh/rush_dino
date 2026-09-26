use std::collections::HashSet;

use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use rushdino_providers::types::ChatResponse;

use crate::{
    engine::AgentConfig,
    engine_bootstrap::{
        resolve_skills_for_prompt, session_title_from_id, system_message, title_from, user_message,
    },
    react_loop::run_react_loop,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

impl crate::engine::AgentEngine {
    /// Run a turn outside the assistant run queue. Reserved for internal agent
    /// conversations; the desktop conversation only runs through the queued
    /// `submit_*_run` paths so turns never interleave.
    pub async fn chat(&self, conversation_id: &str, user_input: &str) -> Result<ChatResponse> {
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
            .ensure_conversation(conversation_id, &title)
            .await?;

        // Always prepend the system message at position 0. It is never stored in
        // the DB (dynamic memory/soul files can change between turns), so it must
        // be reconstructed and injected fresh on every request.
        let skills = resolve_skills_for_prompt(self.skill_manager.as_ref(), user_input).await;
        messages.insert(
            0,
            system_message(
                &self.config,
                self.memory.as_ref(),
                skills,
                self.session_ctx.as_ref(),
                &self.agent_manager.list(),
            ),
        );

        // Track which message IDs are already persisted in the DB so we can detect
        // compaction (messages that disappear) and new messages (messages to save).
        // The system prompt is ephemeral (rebuilt each turn) and never stored.
        let sys_prompt_id = messages[0].id.clone();
        let persisted_ids: HashSet<String> = messages[1..].iter().map(|m| m.id.clone()).collect();

        let user_msg = user_message(user_input);
        self.conversation
            .save_message(conversation_id, &user_msg)
            .await?;
        self.maybe_ingest_message("conversation_message", &user_msg)
            .await;
        let user_msg_id = user_msg.id.clone();
        messages.push(user_msg);

        // Collect all IDs the DB knows about before the react loop.
        let mut all_pre_loop_db_ids = persisted_ids;
        all_pre_loop_db_ids.insert(user_msg_id);

        let (graph_context, memory_context) = tokio::join!(
            self.build_graph_context_message(user_input, Some(conversation_id)),
            self.build_memory_context_message(user_input)
        );
        if let Some(graph_message) = graph_context {
            messages[0].content.push_str("\n\n");
            messages[0].content.push_str(&graph_message.content);
        }

        if let Some(memory_message) = memory_context {
            messages[0].content.push_str("\n\n");
            messages[0].content.push_str(&memory_message.content);
        }

        let context = ToolExecutionContext {
            session_id: None,
            conversation_id: Some(conversation_id.to_owned()),
            run_id: None,
            delegation_depth: 0,
            workspace_override: None,
            parent_context: None,
            ws_event_tx: None,
        };

        let effective_config = AgentConfig {
            thinking_level: self.effective_thinking_level(),
            ..self.config.clone()
        };
        let (response, all_messages, timing_records) = crate::spend::ensure(
            &self.spend,
            crate::spend::Origin::Background,
            Some(conversation_id.to_owned()),
            with_tool_execution_context(
                context,
                run_react_loop(
                    self.provider.clone(),
                    self.tool_registry.clone(),
                    self.session_ctx.clone(),
                    messages,
                    &effective_config,
                    None,
                    None,
                ),
            ),
        )
        .await?;

        // Delete BOOTSTRAP.md once onboarding is complete, indicated by the presence
        // of IDENTITY.md (written by the agent during the onboarding ritual).
        // This keeps BOOTSTRAP.md injected across the full multi-turn onboarding
        // conversation rather than removing it after just the first response.
        if self.memory.read_named("IDENTITY.md").is_ok() {
            self.memory.delete_named("BOOTSTRAP.md");
        }

        // Persist compaction: if any previously-saved message ID is absent from
        // all_messages, the react loop compacted it away. Delete those rows so the DB
        // matches what the agent actually used as context.
        let current_ids: HashSet<&str> = all_messages.iter().map(|m| m.id.as_str()).collect();
        let dropped: Vec<String> = all_pre_loop_db_ids
            .iter()
            .filter(|id| !current_ids.contains(id.as_str()))
            .cloned()
            .collect();
        if !dropped.is_empty() {
            self.conversation
                .delete_messages_by_ids(conversation_id, &dropped)
                .await?;
        }

        // Save every message that is not already in the DB and not an ephemeral
        // message (system prompt or graph context).
        let is_ephemeral = |id: &str| -> bool { id == sys_prompt_id };
        for message in &all_messages {
            if !all_pre_loop_db_ids.contains(&message.id) && !is_ephemeral(&message.id) {
                self.conversation
                    .save_message(conversation_id, message)
                    .await?;
                self.maybe_ingest_message("conversation_message", message)
                    .await;
            }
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

        Ok(response)
    }
}
