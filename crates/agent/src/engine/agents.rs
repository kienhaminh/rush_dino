use std::collections::HashMap;

use rushdino_common::Result;

use crate::{
    agent_loops::{
        AgentLoop, AgentLoopRun, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput,
    },
    agent_manager::AgentTemplate,
    agent_message_store::AgentMessage,
    agent_progress::{derive_agent_statuses, AgentLiveStatus},
    system_broker::InputRequest,
};

impl super::AgentEngine {
    pub fn groups(&self) -> crate::groups::Groups {
        crate::groups::Groups::new(self.message_store.clone())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_team_activity_messages_filtered(
        &self,
        limit: i64,
        before: Option<(&str, &str)>,
        agent: Option<&str>,
        state: Option<crate::agent_message_store::AgentMessageState>,
        since: Option<&str>,
        until: Option<&str>,
        kind: Option<&str>,
        mission_id: Option<&str>,
        exclude_root_source: Option<&str>,
    ) -> Result<Vec<crate::agent_message_store::AgentMessage>> {
        self.message_store
            .list_page_filtered(
                limit,
                before,
                agent,
                state,
                since,
                until,
                kind,
                mission_id,
                exclude_root_source,
            )
            .await
    }

    /// Preview discovery in the bot's direct desktop conversation. This synthetic
    /// context describes the inspector's tools and is never used for dispatch.
    pub fn desktop_tool_descriptions(&self, actor: &str) -> HashMap<String, String> {
        let primary = self.agent_manager.is_main(actor);
        let home = crate::operator_chat::home_id(if primary { "main" } else { actor });
        let ctx = crate::ToolExecutionContext {
            actor_id: actor.to_owned(),
            actor_is_main: primary,
            turn: crate::caller::TurnAuthority::Operator,
            desktop_turn: true,
            conversation_id: Some(home.clone()),
            operator_chat_id: Some(home),
            ..Default::default()
        };
        self.session_ctx()
            .workspace()
            .offered_definitions(&ctx)
            .into_iter()
            .map(|tool| (tool.name, tool.description))
            .collect()
    }

    pub fn list_agent_templates(&self) -> Vec<AgentTemplate> {
        crate::team_ops::list_teammates(&self.agent_manager)
    }

    pub fn get_agent_template(&self, name: &str) -> Option<AgentTemplate> {
        self.agent_manager.get(name)
    }

    /// The model an agent's next turn runs on, with where the choice came from.
    pub fn resolve_agent_model(
        &self,
        template: &crate::agent_manager::AgentTemplate,
    ) -> crate::model_choice::AgentModel {
        crate::model_choice::resolve_agent_model(template, &self.provider)
    }

    pub async fn persist_teammate(
        &self,
        input: crate::team_ops::PersistTeammateInput,
    ) -> Result<AgentTemplate> {
        let slug = crate::team_ops::normalize_agent_name(&input.name);
        let existing = if slug.is_empty() {
            None
        } else {
            self.agent_manager.get(&slug)
        };
        crate::team_ops::validate_capabilities(&self.skill_manager, input.skills.as_deref())?;
        let greet = existing.is_none() && input.greet != Some(false);
        let saved = crate::team_ops::persist_teammate_async(&self.agent_manager, input).await?;
        if saved.is_main {
            if let Err(error) = crate::fresh_bootstrap::mark_completed(&self.pool).await {
                tracing::warn!(%error, "could not retire fresh-install bootstrap after main edit");
            }
        }
        if greet {
            crate::bot_greeting::queue_or_warn(&self.message_store, &saved).await;
        }
        Ok(saved)
    }

    /// Persists an operator direct-chat message that was already handled by the server (a chat
    /// reply that answered a waiting question; its kind keeps the older name `approval_reply`) as
    /// `processed` so it appears in the peer's transcript without queuing a duplicate inbox turn.
    pub async fn record_handled_direct_operator_message(
        &self,
        connection: &mut sqlx::SqliteConnection,
        agent_id: &str,
        message: &str,
    ) -> Result<crate::team_ops::DirectMessageReceipt> {
        let teammate = self
            .agent_manager
            .get(&crate::team_ops::normalize_agent_name(agent_id))
            .ok_or_else(|| {
                rushdino_common::AppError::Validation(format!("unknown agent: {agent_id}"))
            })?;
        let trimmed = message.trim();
        let delivered = crate::agent_message_store::insert_structured(
            connection,
            crate::agent_message_store::SendMessageOptions {
                from: crate::team_ops::OPERATOR_ID.to_owned(),
                to: teammate.id.clone(),
                content: trimmed.to_owned(),
                state: crate::agent_message_store::AgentMessageState::Processed,
                kind: Some("approval_reply".to_owned()),
                ..Default::default()
            },
        )
        .await?;
        let peer_conv = crate::operator_chat::home_id(&teammate.id);
        Ok(crate::team_ops::DirectMessageReceipt {
            message_id: delivered.id,
            agent_id: teammate.id.clone(),
            agent_name: teammate.label(),
            conversation_id: peer_conv,
            from: crate::team_ops::OPERATOR_ID.to_owned(),
            to: teammate.id,
            message: trimmed.to_owned(),
        })
    }

    pub async fn delete_agent_template(&self, name: &str) -> Result<()> {
        self.agent_manager.delete_bot(name).await
    }

    pub async fn derive_agent_statuses(
        &self,
        agent_ids: &[String],
        pending_input_requests: &[InputRequest],
    ) -> Result<HashMap<String, AgentLiveStatus>> {
        derive_agent_statuses(
            self.pool.as_ref(),
            self.bot_events.safety.auto_pause.as_ref(),
            pending_input_requests,
            agent_ids,
        )
        .await
    }

    pub async fn list_agent_loops(&self, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
        AgentLoopStore::new(self.pool.clone()).list(agent_id).await
    }

    pub async fn create_agent_loop(&self, input: CreateAgentLoopInput) -> Result<AgentLoop> {
        AgentLoopStore::new(self.pool.clone())
            .with_safety(self.safety.clone())
            .create(&self.agent_manager, input, chrono::Utc::now())
            .await
    }

    pub async fn update_agent_loop(
        &self,
        id: &str,
        input: UpdateAgentLoopInput,
    ) -> Result<AgentLoop> {
        AgentLoopStore::new(self.pool.clone())
            .with_safety(self.safety.clone())
            .update(id, input, chrono::Utc::now())
            .await
    }

    pub async fn delete_agent_loop(&self, id: &str) -> Result<()> {
        AgentLoopStore::new(self.pool.clone()).delete(id).await
    }

    pub async fn list_agent_loop_runs(&self, id: &str, limit: i64) -> Result<Vec<AgentLoopRun>> {
        AgentLoopStore::new(self.pool.clone())
            .list_runs(id, limit)
            .await
    }

    pub async fn run_agent_loop_now(&self, id: &str) -> Result<(AgentLoop, AgentMessage)> {
        AgentLoopStore::new(self.pool.clone())
            .run_now(
                id,
                &self.agent_manager,
                &self.message_store,
                self.bot_events.safety.auto_pause.as_ref(),
                Some(&self.background),
                chrono::Utc::now(),
            )
            .await
    }

    pub async fn tick_agent_loops(&self) -> Result<usize> {
        self.bot_events.tick_agent_loops().await
    }

    /// Opens the traces of model calls made outside any turn.
    pub(super) fn background_spans(&self) -> crate::tracing::SpanOpener {
        crate::tracing::SpanOpener::new(
            self.tracer.clone(),
            crate::background_model::trace_identity(
                &self.provider,
                &self.provider_name,
                self.provider.model(),
            ),
        )
    }
}
