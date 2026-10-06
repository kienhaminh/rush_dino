//! Epoch boundaries for conversations and Workflow runs.
use std::collections::HashSet;

use rushdino_common::models::Message;
use rushdino_common::Result;

use crate::{
    agent_manager::AgentTemplate,
    conversation_completion::TurnCompletion,
    epoch::{prompt_snapshot, Epoch, EpochSnapshot, EpochStatus, PromptVariant},
    tool_registry::SessionToolContext,
};

impl crate::engine::AgentEngine {
    pub(crate) async fn current_epoch_snapshot(&self, variant: PromptVariant) -> EpochSnapshot {
        self.epoch_snapshot_with(
            variant,
            self.session_ctx.as_ref(),
            self.agent_manager.list(),
        )
        .await
    }

    /// The agents a conversation's prompt of this variant lists. Main's leaves out the PMs and
    /// specialists of Projects, so creating a Project or a specialist is not a pending change of
    /// Main; a Workflow run's Epoch lists them all, since its nodes may use them.
    async fn listed_agents(&self, variant: PromptVariant) -> Vec<AgentTemplate> {
        let mut agents = self.agent_manager.list();
        if variant != PromptVariant::Operator {
            return agents;
        }
        match sqlx::query_scalar::<_, String>(
            "SELECT agent_id FROM project_team_members UNION SELECT agent_id FROM project_pm",
        )
        .fetch_all(self.pool.as_ref())
        .await
        {
            Ok(ids) => {
                let project_agents: HashSet<String> = ids.into_iter().collect();
                agents.retain(|agent| !project_agents.contains(&agent.name));
            }
            Err(error) => tracing::warn!("Project agents are not hidden from Main: {error}"),
        }
        agents
    }

    async fn epoch_snapshot_with(
        &self,
        variant: PromptVariant,
        tools: &SessionToolContext,
        agents: Vec<AgentTemplate>,
    ) -> EpochSnapshot {
        let mut snapshot = prompt_snapshot(
            &self.config,
            self.memory.as_ref(),
            self.skill_manager.as_ref(),
            tools,
            agents,
            variant,
        )
        .await;
        if let Err(error) = self.epochs.with_learning(&mut snapshot, variant).await {
            tracing::warn!("learning guidance unavailable: {error}");
        }
        snapshot
    }

    /// The prompt a conversation's next Epoch would freeze, with its Project's
    /// approved Specs and, for a general background session, the tools of
    /// its kind of action.
    async fn conversation_snapshot(
        &self,
        conversation_id: &str,
        variant: PromptVariant,
    ) -> EpochSnapshot {
        let tools = match self.background_kind(conversation_id).await {
            Ok(None) => None,
            Ok(Some(kind)) => Some(self.background_tooling(kind)),
            Err(error) => {
                tracing::warn!(conversation_id, "background session scope: {error}");
                Some(SessionToolContext::new(Vec::new()))
            }
        };
        let agents = self.listed_agents(variant).await;
        let mut snapshot = match &tools {
            Some(tools) => self.epoch_snapshot_with(variant, tools, agents).await,
            None => {
                self.epoch_snapshot_with(variant, self.session_ctx.as_ref(), agents)
                    .await
            }
        };
        let conversation = self
            .conversation
            .get_conversation(conversation_id)
            .await
            .ok();
        if let Some(project) = conversation
            .as_ref()
            .and_then(|conversation| conversation.project_id.as_ref())
        {
            match crate::project_context::snapshot(&self.pool, self.memory.root(), project).await {
                Ok(context) => snapshot.layers.project_context = context,
                Err(error) => tracing::warn!(project, "Project context: {error}"),
            }
        }
        if conversation.is_some_and(|conversation| conversation.source == "background") {
            snapshot.layers.l1_static.push_str("\n\nYou are executing a UI action in a dedicated background session. Complete the requested work and report its result in this session. This is separate from the operator's Main conversation.");
        }
        snapshot
    }

    pub(crate) async fn conversation_epoch(&self, conversation_id: &str) -> Result<Epoch> {
        let variant = PromptVariant::Operator;
        if let Some(binding) = self.epochs.conversation_binding(conversation_id).await? {
            if binding.variant == variant {
                return Ok(binding.epoch);
            }
        }
        let fresh = self.conversation_snapshot(conversation_id, variant).await;
        self.epochs
            .conversation_epoch(conversation_id, variant, fresh)
            .await
    }

    pub(crate) async fn complete_conversation_turn(
        &self,
        conversation_id: &str,
        turn: TurnCompletion<'_>,
        refresh_prompt: bool,
    ) -> Result<Vec<Message>> {
        self.conversation
            .complete_turn(conversation_id, turn, async {
                if !refresh_prompt {
                    return Ok(None);
                }
                Ok(Some((
                    PromptVariant::Operator,
                    self.conversation_snapshot(conversation_id, PromptVariant::Operator)
                        .await,
                )))
            })
            .await
    }

    pub async fn conversation_epoch_status(&self, conversation_id: &str) -> Result<EpochStatus> {
        let Some(binding) = self.epochs.conversation_binding(conversation_id).await? else {
            return Ok(EpochStatus {
                epoch_id: None,
                pending_changes: false,
            });
        };
        let fresh = self
            .conversation_snapshot(conversation_id, binding.variant)
            .await;
        Ok(EpochStatus {
            pending_changes: binding.epoch.digest != fresh.digest(),
            epoch_id: Some(binding.epoch.id),
        })
    }

    /// The Workflow run's Epoch, kept until the run ends. Runs admitted without
    /// one bind it here, on first use.
    pub async fn workflow_run_epoch(&self, workflow_id: &str) -> Result<Epoch> {
        if let Some(epoch) = self.epochs.workflow_run_epoch(workflow_id).await? {
            return Ok(epoch);
        }
        let fresh = self
            .epochs
            .capture(self.current_epoch_snapshot(PromptVariant::Operator).await)
            .await?;
        self.epochs
            .bind_workflow_run_once(workflow_id, &fresh.id)
            .await
    }

    /// Captures the current prompts as an Epoch for a Run being admitted.
    pub async fn capture_run_epoch(&self) -> Result<String> {
        let snapshot = self.current_epoch_snapshot(PromptVariant::Operator).await;
        Ok(self.epochs.capture(snapshot).await?.id)
    }

    pub async fn workflow_run_epoch_id(&self, workflow_id: &str) -> Result<Option<String>> {
        self.epochs.workflow_run_epoch_id(workflow_id).await
    }
}
