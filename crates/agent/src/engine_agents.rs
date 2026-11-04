use rushdino_common::Result;

use crate::{
    agent_manager::AgentTemplate,
    agent_progress::{build_lanes_from_conversation_store, AgentProgressLane},
};

impl crate::engine::AgentEngine {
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
        let Some(message) = self.message_store.get_exchange(message_id).await? else {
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
        input: crate::team_ops::PersistTeammateInput,
    ) -> Result<AgentTemplate> {
        let existing = self
            .agent_manager
            .get(&crate::team_ops::normalize_agent_name(&input.name));
        let tools = input
            .tools
            .as_deref()
            .filter(|tools| !tools.trim().is_empty())
            .or_else(|| {
                input
                    .data_capable
                    .then_some(crate::team_ops::DEFAULT_DATA_TOOLS)
            })
            .or_else(|| existing.as_ref().and_then(|agent| agent.tools.as_deref()))
            .or(Some(crate::team_ops::DEFAULT_TEAM_TOOLS));
        let skills = input
            .skills
            .as_deref()
            .or_else(|| existing.as_ref().and_then(|agent| agent.skills.as_deref()));
        crate::team_ops::validate_capabilities(
            &self.tool_registry,
            &self.skill_manager,
            tools,
            skills,
            false,
        )?;
        crate::team_ops::persist_teammate(&self.agent_manager, input)
    }

    pub async fn assign_work_to_agent(
        &self,
        input: crate::team_ops::AssignWorkInput,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        let context = crate::tools::bash::current_tool_execution_context();
        let (profile_id, model) = if let Some(context) = context {
            let run_id = context.run_id.ok_or_else(|| {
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
        )
        .await
    }

    pub async fn handoff_between_agents(
        &self,
        input: crate::team_ops::HandoffInput,
    ) -> Result<crate::agent_message_store::AgentMessage> {
        crate::team_ops::handoff(&self.agent_manager, &self.message_store, input).await
    }

    pub async fn delete_agent_template(&self, name: &str) -> Result<()> {
        let assigned: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM project_pm WHERE agent_id=?)")
                .bind(name)
                .fetch_one(self.pool.as_ref())
                .await?;
        if assigned {
            return Err(rushdino_common::AppError::Conflict(
                "Reassign the Project before deleting its PM".into(),
            ));
        }
        let project_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM project_team_members WHERE agent_id=?)",
        )
        .bind(name)
        .fetch_one(self.pool.as_ref())
        .await?;
        if project_member {
            return Err(rushdino_common::AppError::Conflict(
                "remove the global agent from every Project before deleting its definition".into(),
            ));
        }
        self.agent_manager.delete(name)
    }

    pub async fn build_agent_progress_lanes(
        &self,
        lookback_minutes: u32,
        per_column: usize,
        active_window_seconds: u32,
    ) -> Result<Vec<AgentProgressLane>> {
        let templates = self.agent_manager.list();
        build_lanes_from_conversation_store(
            self.conversation.as_ref(),
            templates,
            lookback_minutes,
            per_column,
            active_window_seconds,
            chrono::Utc::now(),
        )
        .await
    }
}
