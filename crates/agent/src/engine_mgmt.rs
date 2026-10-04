use std::{
    path::PathBuf,
    sync::{Arc, RwLock},
};

use rushdino_common::{models::Message, Result};
use rushdino_providers::types::ThinkingLevel;

use crate::{
    agent_manager::AgentTemplate,
    memory::MemoryManager,
    skill_manager::Skill,
    tool_registry::{SessionToolContext, ToolRegistry},
};

impl crate::engine::AgentEngine {
    pub async fn list_owned_conversations(
        &self,
        owner_id: &str,
    ) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation.list_owned_conversations(owner_id).await
    }
    pub async fn get_owned_conversation(
        &self,
        owner_id: &str,
        id: &str,
    ) -> Result<rushdino_common::models::Conversation> {
        self.conversation.get_owned_conversation(owner_id, id).await
    }
    pub async fn create_owned_conversation(
        &self,
        owner_id: &str,
        source: &str,
        title: &str,
    ) -> Result<rushdino_common::models::Conversation> {
        self.conversation
            .create_owned_conversation(owner_id, source, title)
            .await
    }
    pub async fn list_project_conversations(
        &self,
        owner_id: &str,
        project_id: &str,
    ) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation
            .list_project_conversations(owner_id, project_id)
            .await
    }
    pub async fn list_conversations(&self) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation.list_conversations().await
    }

    pub async fn list_agent_conversations(
        &self,
    ) -> Result<Vec<rushdino_common::models::Conversation>> {
        self.conversation.list_agent_conversations().await
    }

    pub async fn latest_usage_metric(
        &self,
        conversation_id: &str,
    ) -> Result<Option<crate::usage_metrics_store::UsageMetricSnapshot>> {
        self.usage_metrics
            .latest_usage_for_conversation(conversation_id)
            .await
    }

    /// Returns the response duration in milliseconds for the most recent completed
    /// run associated with this conversation. Returns `None` if no completed run exists
    /// or if timing data is unavailable.
    pub async fn latest_run_timing_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Option<i64>> {
        let runs = self
            .runtime
            .list_runs(crate::runtime::RunListFilter {
                conversation_id: Some(conversation_id.to_owned()),
                state: Some(crate::runtime::RunState::Completed),
                limit: 1,
                ..Default::default()
            })
            .await?;

        let Some(run) = runs.into_iter().next() else {
            return Ok(None);
        };

        let (Some(started), Some(completed)) = (run.started_at, run.completed_at) else {
            return Ok(None);
        };

        let Ok(start) = chrono::DateTime::parse_from_rfc3339(&started) else {
            return Ok(None);
        };
        let Ok(end) = chrono::DateTime::parse_from_rfc3339(&completed) else {
            return Ok(None);
        };

        Ok(Some((end - start).num_milliseconds()))
    }

    pub async fn get_conversation_messages(&self, id: &str) -> Result<Vec<Message>> {
        let mut messages = self.conversation.get_messages(id).await?;
        let ids = messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let links = self.tracer.traces_for_messages(&ids).await;
        for message in &mut messages {
            if let Some(trace_id) = links.get(&message.id) {
                message.trace_id = Some(trace_id.clone());
            }
        }
        Ok(messages)
    }

    pub fn trace_store(&self) -> &Arc<crate::tracing::TraceStore> {
        &self.tracer
    }

    pub fn trace_identity(&self) -> crate::tracing::ModelIdentity {
        crate::tracing::ModelIdentity {
            provider: self.provider_name.clone(),
            model: self.provider.model().to_owned(),
            auth_method: match self.auth_method {
                rushdino_common::config::AuthMethod::ApiKey => "apikey",
                rushdino_common::config::AuthMethod::OAuth => "oauth",
                rushdino_common::config::AuthMethod::None => "none",
            }
            .to_owned(),
        }
    }

    /// Ensure the desktop conversation exists.
    pub async fn ensure_app_conversations(&self) -> Result<rushdino_common::models::Conversation> {
        self.conversation
            .create_user_conversation_with_id("desktop", "Desktop", "local", "desktop")
            .await
    }

    pub async fn get_session_record(
        &self,
        id: &str,
    ) -> Result<crate::conversation::ConversationRecord> {
        self.conversation.get_conversation_record(id).await
    }

    pub async fn reset_session(&self, id: &str) -> Result<()> {
        self.conversation.reset_conversation(id).await?;
        self.runtime.delete_session_runs(id).await
    }

    pub fn config(&self) -> &crate::engine::AgentConfig {
        &self.config
    }

    /// Effective thinking level: override if set, otherwise static config.
    pub fn effective_thinking_level(&self) -> ThinkingLevel {
        self.thinking_level_override
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| self.config.thinking_level.clone())
    }

    /// Replace the override Arc with an externally-managed shared one.
    /// Call immediately after construction to link the engine to RuntimeState.
    pub fn set_thinking_level_override_arc(&mut self, arc: Arc<RwLock<Option<ThinkingLevel>>>) {
        self.thinking_level_override = arc;
    }

    pub fn memory(&self) -> &MemoryManager {
        &self.memory
    }

    pub fn skill_manager(&self) -> &crate::skill_manager::SkillManager {
        &self.skill_manager
    }

    pub fn tool_registry(&self) -> &ToolRegistry {
        &self.tool_registry
    }

    pub fn session_ctx(&self) -> &SessionToolContext {
        &self.session_ctx
    }

    pub fn trust(&self) -> &crate::trust::TrustStore {
        &self.trust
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
        let member = self
            .project_team
            .owner_of(&crate::team_ops::normalize_agent_name(&input.name))
            .await?;
        let validate = match member.as_ref().map(|member| member.role.as_str()) {
            Some("pm") => crate::tools::agent_team::validate_project_pm_capabilities,
            Some(_) => crate::tools::agent_team::validate_project_specialist_capabilities,
            None => crate::tools::agent_team::validate_capabilities,
        };
        validate(&self.tool_registry, &self.skill_manager, tools, skills)?;
        let created = existing.is_none();
        let name = input.name.clone();
        let template = crate::team_ops::persist_teammate(&self.agent_manager, input)?;
        if created {
            self.trust.mark_new(&name).await?;
        }
        Ok(template)
    }

    pub async fn assign_work_to_agent(
        &self,
        input: crate::team_ops::AssignWorkInput,
    ) -> Result<crate::team_ops::AssignmentRecord> {
        if let Some(member) = self.project_team.owner_of(&input.agent_id).await? {
            let run = self
                .project_requests
                .enqueue_background(&member.project_id, &input.message, Some(&input.message))
                .await?;
            let pm = self
                .project_team
                .pm(&member.project_id)
                .await?
                .ok_or_else(|| rushdino_common::AppError::Validation("Project has no PM".into()))?;
            return Ok(crate::team_ops::AssignmentRecord {
                assignment_id: run.id,
                agent_id: pm.agent_id.clone(),
                agent_name: pm.agent_id,
                conversation_id: run.session_id.ok_or_else(|| {
                    rushdino_common::AppError::Validation(
                        "Project background run has no session".into(),
                    )
                })?,
                from: "operator".into(),
                to: input.agent_id,
                message: input.message,
            });
        }
        crate::team_ops::assign_work(
            &self.agent_manager,
            &self.message_store,
            &self.conversation,
            input,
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
        self.project_team.remove_specialist(name).await?;
        self.agent_manager.delete(name)
    }

    pub fn list_skills(&self) -> Result<Vec<Skill>> {
        self.skill_manager.list()
    }

    pub fn save_skill(&self, skill: &Skill) -> Result<PathBuf> {
        self.skill_manager.save(skill)
    }

    pub fn delete_skill(&self, name: &str) -> Result<()> {
        self.skill_manager.delete(name)
    }
}
