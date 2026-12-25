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
            turn: if primary {
                crate::caller::TurnAuthority::Main
            } else {
                crate::caller::TurnAuthority::Agent
            },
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
        let skills = input
            .skills
            .as_deref()
            .or_else(|| existing.as_ref().and_then(|agent| agent.skills.as_deref()));
        crate::team_ops::validate_capabilities(&self.skill_manager, skills)?;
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

    pub async fn assign_work_to_agent(
        &self,
        input: crate::team_ops::AssignWorkInput,
        context: Option<&crate::runtime_context::ToolExecutionContext>,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        let (profile_id, model) = if let Some(context) = context {
            let run_id = context.run_id.as_deref().ok_or_else(|| {
                rushdino_common::AppError::Validation(
                    "assignment requires the caller's active run profile".into(),
                )
            })?;
            let row = sqlx::query_as::<_, (Option<String>, String)>(
                "SELECT fallback_profile_id, model FROM runtime_runs WHERE id=? AND state='running'",
            )
            .bind(run_id)
            .fetch_optional(self.pool.as_ref()).await?
            .ok_or_else(|| rushdino_common::AppError::Validation(
                "assignment requires the caller's active run profile".into(),
            ))?;
            let profile_id = row.0.filter(|id| !id.is_empty()).ok_or_else(|| {
                rushdino_common::AppError::Validation(
                    "assignment requires the caller's active run profile".into(),
                )
            })?;
            (profile_id, row.1)
        } else {
            let selected = self.background.selected_profile().await?;
            (selected.profile_id, selected.provider.model().to_owned())
        };
        crate::team_ops::assign_work(
            &self.agent_manager,
            &self.message_store,
            &self.conversation,
            input,
            &profile_id,
            &model,
            context,
        )
        .await
    }

    /// Persists an operator direct-chat message that was already handled by the server (a chat
    /// reply that answered a waiting question; its kind keeps the older name `approval_reply`) as
    /// `processed` so it appears in the peer's transcript without queuing a duplicate inbox turn.
    pub async fn record_handled_direct_operator_message(
        &self,
        agent_id: &str,
        message: &str,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        let teammate = self
            .agent_manager
            .get(&crate::team_ops::normalize_agent_name(agent_id))
            .ok_or_else(|| {
                rushdino_common::AppError::Validation(format!("unknown agent: {agent_id}"))
            })?;
        let trimmed = message.trim();
        let delivered = self
            .message_store
            .send_structured(crate::agent_message_store::SendMessageOptions {
                from: crate::team_ops::OPERATOR_ID.to_owned(),
                to: teammate.id.clone(),
                content: trimmed.to_owned(),
                state: crate::agent_message_store::AgentMessageState::Processed,
                kind: Some("approval_reply".to_owned()),
                ..Default::default()
            })
            .await?;
        let peer_conv = crate::operator_chat::home_id(&teammate.id);
        self.conversation.notify_commit(&peer_conv);
        Ok(crate::team_ops::AssignmentRecord {
            assignment_id: delivered.id,
            agent_id: teammate.id.clone(),
            agent_name: teammate.label(),
            conversation_id: peer_conv,
            from: crate::team_ops::OPERATOR_ID.to_owned(),
            to: teammate.id,
            message: trimmed.to_owned(),
        })
    }

    pub async fn dispatch_board_task(
        &self,
        id: &str,
        input: crate::team_ops::AssignWorkInput,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        let selected = self.background.selected_profile().await?;
        crate::team_ops::assign_work_with_root(
            &self.agent_manager,
            &self.message_store,
            &self.conversation,
            input,
            &selected.profile_id,
            selected.provider.model(),
            None,
            crate::team_ops::AssignmentRoute::Board(id),
        )
        .await
    }

    pub async fn wake_bot_for_board_comment(
        &self,
        task_id: &str,
        target_agent: &str,
        message: &str,
        reopen_task: bool,
    ) -> Result<()> {
        let Some(bot) = self.agent_manager.get(target_agent) else {
            return Ok(());
        };
        if !(bot.is_main || bot.inbox_enabled) {
            return Ok(());
        }
        let selected = self.background.selected_profile().await.ok();
        let options = crate::agent_message_store::SendMessageOptions {
            from: crate::team_board::BOARD_SENDER.to_owned(),
            to: bot.id,
            content: message.to_owned(),
            state: crate::agent_message_store::AgentMessageState::Pending,
            kind: Some("handoff".to_owned()),
            assignment_profile_id: selected.as_ref().map(|s| s.profile_id.clone()),
            assignment_model: selected.as_ref().map(|s| s.provider.model().to_owned()),
            ..Default::default()
        };
        if reopen_task {
            let _ = self.message_store.send_board_task(task_id, options).await?;
        } else {
            let _ = self.message_store.send_structured(options).await?;
        }
        Ok(())
    }

    /// Admit one retriable operator assignment with a durable receipt.
    pub async fn assign_work_to_agent_once(
        &self,
        input: crate::team_ops::AssignWorkInput,
        request_id: &str,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        if request_id.trim().is_empty() || request_id.len() > 256 {
            return Err(rushdino_common::AppError::Validation(
                "invalid requestId".into(),
            ));
        }
        let agent_id = self
            .agent_manager
            .resolve(&crate::team_ops::normalize_agent_name(&input.agent_id))?;
        let message = input.message.trim();
        if let Some(record) = self
            .message_store
            .operator_assignment_receipt(request_id, &agent_id, message)
            .await?
        {
            return Ok(record);
        }
        let selected = self.background.selected_profile().await?;
        crate::team_ops::assign_work_with_root(
            &self.agent_manager,
            &self.message_store,
            &self.conversation,
            input,
            &selected.profile_id,
            selected.provider.model(),
            None,
            crate::team_ops::AssignmentRoute::Retriable(request_id),
        )
        .await
    }

    /// Queue a paired Telegram operator's direct message on its own peer inbox lane.
    pub async fn assign_telegram_dm_to_agent(
        &self,
        input: crate::team_ops::AssignWorkInput,
        root_conversation_id: &str,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' \
             AND source=? AND kind='user' AND parent_id IS NULL AND archived_at IS NULL)",
        )
        .bind(root_conversation_id)
        .bind(rushdino_common::models::TELEGRAM_DM_SOURCE)
        .fetch_one(self.pool.as_ref())
        .await?;
        if !valid {
            return Err(rushdino_common::AppError::Validation(
                "direct peer turn requires an active Telegram DM conversation".into(),
            ));
        }
        let selected = self.background.selected_profile().await?;
        crate::team_ops::assign_work_with_root(
            &self.agent_manager,
            &self.message_store,
            &self.conversation,
            input,
            &selected.profile_id,
            selected.provider.model(),
            None,
            crate::team_ops::AssignmentRoute::Direct(root_conversation_id),
        )
        .await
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
            self.inbox_dispatcher.safety.auto_pause.as_ref(),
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
                self.inbox_dispatcher.safety.auto_pause.as_ref(),
                Some(&self.background),
                chrono::Utc::now(),
            )
            .await
    }

    pub async fn tick_agent_loops(&self) -> Result<usize> {
        self.inbox_dispatcher.tick_agent_loops().await
    }

    pub async fn list_event_triggers(
        &self,
        target_bot_id: Option<&str>,
    ) -> Result<Vec<crate::EventTrigger>> {
        crate::EventTriggerStore::new(self.pool.clone())
            .list(target_bot_id)
            .await
    }

    pub async fn create_event_trigger(
        &self,
        input: crate::CreateEventTriggerInput,
    ) -> Result<crate::EventTrigger> {
        crate::EventTriggerStore::new(self.pool.clone())
            .create(input, &self.agent_manager)
            .await
    }

    pub async fn update_event_trigger(
        &self,
        id: &str,
        input: crate::UpdateEventTriggerInput,
    ) -> Result<crate::EventTrigger> {
        crate::EventTriggerStore::new(self.pool.clone())
            .update(id, input, &self.agent_manager)
            .await
    }

    pub async fn delete_event_trigger(&self, id: &str) -> Result<()> {
        crate::EventTriggerStore::new(self.pool.clone())
            .delete(id)
            .await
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

    /// The trigger store, checking conditions with each target bot's own model.
    fn judged_event_triggers(&self) -> crate::EventTriggerStore {
        crate::EventTriggerStore::new(self.pool.clone()).with_judge(std::sync::Arc::new(
            crate::runtime::trigger_condition::ModelConditionJudge {
                background: self.background.clone(),
                agent_manager: self.agent_manager.clone(),
                usage_metrics: self.usage_metrics.clone(),
                spans: self.background_spans(),
            },
        ))
    }

    pub async fn test_event_trigger(
        &self,
        id: &str,
        input: crate::TestEventTriggerInput,
    ) -> Result<crate::TestEventTriggerOutcome> {
        self.judged_event_triggers()
            .test_condition(id, input, &self.safety)
            .await
    }

    pub async fn fire_event_trigger(
        &self,
        id: &str,
        input: crate::FireEventTriggerInput,
    ) -> Result<crate::FireEventTriggerOutcome> {
        self.judged_event_triggers()
            .fire(
                id,
                input,
                &self.agent_manager,
                &self.message_store,
                &self.safety,
                chrono::Utc::now(),
            )
            .await
    }

    pub async fn list_event_trigger_deliveries(
        &self,
        trigger_id: &str,
        limit: i64,
    ) -> Result<Vec<crate::EventTriggerDelivery>> {
        crate::EventTriggerStore::new(self.pool.clone())
            .list_deliveries(trigger_id, limit)
            .await
    }
}
