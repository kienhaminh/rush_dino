use std::collections::HashMap;

use rushdino_common::Result;

use crate::{
    agent_loops::{
        AgentLoop, AgentLoopRun, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput,
    },
    agent_manager::AgentTemplate,
    agent_message_store::AgentMessage,
    agent_progress::{
        build_lanes_from_conversation_store, derive_agent_statuses, AgentLiveStatus,
        AgentProgressLane, AgentProgressWindow,
    },
    system_broker::InputRequest,
};

impl super::AgentEngine {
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

    pub async fn list_team_activity_messages(
        &self,
        limit: i64,
        before: Option<(&str, &str)>,
        agent: Option<&str>,
        state: Option<crate::agent_message_store::AgentMessageState>,
        since: Option<&str>,
    ) -> Result<Vec<crate::agent_message_store::AgentMessage>> {
        self.message_store
            .list_page(limit, before, agent, state, since)
            .await
    }

    pub async fn get_team_activity_message(
        &self,
        message_id: &str,
    ) -> Result<
        Option<(
            crate::agent_message_store::AgentMessage,
            Vec<crate::agent_message_store::AgentMessage>,
            bool,
        )>,
    > {
        let Some(message) = self.message_store.get(message_id).await? else {
            return Ok(None);
        };
        let (replies, replies_truncated) = self.message_store.replies(message_id).await?;
        Ok(Some((message, replies, replies_truncated)))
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
        mut input: crate::team_ops::PersistTeammateInput,
    ) -> Result<AgentTemplate> {
        let slug = crate::team_ops::normalize_agent_name(&input.name);
        let is_main = slug == crate::agent_manager::MAIN_BOT_ID;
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
        let unset = |v: &Option<String>| v.as_deref().is_none_or(|s| s.trim().is_empty());
        if existing.is_none() && !is_main && unset(&input.model) && unset(&input.model_tier) {
            input.model = Some(crate::model_choice::default_bot_model(&self.provider).to_owned());
        }
        let greet = existing.is_none() && !is_main && input.greet != Some(false);
        let saved = crate::team_ops::persist_teammate_async(&self.agent_manager, input).await?;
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
        let agent_id = crate::team_ops::normalize_agent_name(&input.agent_id);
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
            None,
            Some(request_id),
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
            Some(root_conversation_id),
            None,
        )
        .await
    }

    pub async fn delete_agent_template(&self, name: &str) -> Result<()> {
        self.agent_manager.delete_bot(name).await
    }

    pub async fn build_agent_progress_lanes(
        &self,
        lookback_minutes: u32,
        per_column: usize,
        active_window_seconds: u32,
        pending_input_requests: &[InputRequest],
    ) -> Result<Vec<AgentProgressLane>> {
        let templates = self.agent_manager.list();
        build_lanes_from_conversation_store(
            self.conversation.as_ref(),
            self.inbox_dispatcher.safety.auto_pause.as_ref(),
            pending_input_requests,
            templates,
            AgentProgressWindow {
                lookback_minutes,
                per_column,
                active_window_seconds,
                now: chrono::Utc::now(),
            },
        )
        .await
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
            .create(&self.agent_manager, input, chrono::Utc::now())
            .await
    }

    pub async fn update_agent_loop(
        &self,
        id: &str,
        input: UpdateAgentLoopInput,
    ) -> Result<AgentLoop> {
        AgentLoopStore::new(self.pool.clone())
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

    pub async fn fire_event_trigger(
        &self,
        id: &str,
        input: crate::FireEventTriggerInput,
    ) -> Result<crate::FireEventTriggerOutcome> {
        crate::EventTriggerStore::new(self.pool.clone())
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
