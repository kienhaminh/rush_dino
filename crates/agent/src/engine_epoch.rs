//! Epoch boundaries for conversations and Plan runs.
use std::collections::HashSet;

use rushdino_common::Result;

use crate::{
    agent_manager::AgentTemplate,
    epoch::{prompt_snapshot, Epoch, EpochRefresh, EpochSnapshot, EpochStatus, PromptVariant},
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
    /// Main; a Plan run's Epoch lists them all, since its nodes may use them.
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
    /// Pinned Documents and, for a general background session, the tools of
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
            match self.pins.layer(project).await {
                Ok(pinned) => snapshot.layers.pinned = pinned,
                Err(error) => tracing::warn!(project, "pinned documents: {error}"),
            }
        }
        if conversation.is_some_and(|conversation| conversation.source == "background") {
            snapshot.layers.l1_static.push_str("\n\nYou are executing a UI action in a dedicated background session. Complete the requested work and report its result in this session. This is separate from the operator's Main conversation.");
        }
        snapshot
    }

    pub(crate) async fn conversation_epoch(&self, conversation_id: &str) -> Result<Epoch> {
        let variant = PromptVariant::Operator;
        let fresh = self.conversation_snapshot(conversation_id, variant).await;
        self.epochs
            .conversation_epoch(conversation_id, variant, fresh)
            .await
    }

    /// Applies pending changes to a conversation now.
    pub async fn refresh_conversation_epoch(&self, conversation_id: &str) -> Result<EpochRefresh> {
        self.conversation.get_conversation(conversation_id).await?;
        let binding = self.epochs.conversation_binding(conversation_id).await?;
        let variant = binding
            .as_ref()
            .map_or(PromptVariant::Operator, |binding| binding.variant);
        let fresh = self.conversation_snapshot(conversation_id, variant).await;
        let epoch = self
            .epochs
            .rebind_conversation(conversation_id, variant, fresh)
            .await?;
        Ok(EpochRefresh {
            epoch_id: epoch.id,
            previous_epoch_id: binding.map(|binding| binding.epoch.id),
            pending_changes: false,
        })
    }

    pub(crate) async fn rebind_epoch(&self, conversation_id: &str) {
        if let Err(error) = self.refresh_conversation_epoch(conversation_id).await {
            tracing::warn!(conversation_id, "epoch rebind: {error}");
        }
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
            pending_changes: fresh.digest() != binding.epoch.digest,
            epoch_id: Some(binding.epoch.id),
        })
    }

    /// The Plan run's Epoch, kept until the run ends. Runs admitted without
    /// one bind it here, on first use.
    pub async fn plan_run_epoch(&self, plan_id: &str) -> Result<Epoch> {
        if let Some(epoch) = self.epochs.plan_run_epoch(plan_id).await? {
            return Ok(epoch);
        }
        let fresh = self
            .epochs
            .capture(self.current_epoch_snapshot(PromptVariant::Operator).await)
            .await?;
        self.epochs.bind_plan_run_once(plan_id, &fresh.id).await
    }

    /// Captures the current prompts as an Epoch for a Run being admitted.
    pub async fn capture_run_epoch(&self) -> Result<String> {
        let snapshot = self.current_epoch_snapshot(PromptVariant::Operator).await;
        Ok(self.epochs.capture(snapshot).await?.id)
    }

    pub async fn plan_run_epoch_id(&self, plan_id: &str) -> Result<Option<String>> {
        self.epochs.plan_run_epoch_id(plan_id).await
    }
}
