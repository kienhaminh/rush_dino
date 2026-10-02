//! Epoch boundaries for conversations and Plan runs.
use std::collections::HashSet;

use rushdino_common::Result;

use crate::epoch::{
    diff::{self, EpochDiff},
    prompt_snapshot, Epoch, EpochRefresh, EpochSnapshot, EpochStatus, PromptVariant,
};

impl crate::engine::AgentEngine {
    pub(crate) async fn current_epoch_snapshot(&self, variant: PromptVariant) -> EpochSnapshot {
        prompt_snapshot(
            &self.config,
            self.memory.as_ref(),
            self.skill_manager.as_ref(),
            self.session_ctx.as_ref(),
            self.agent_manager.list(),
            variant,
        )
        .await
    }

    /// The prompt a conversation's next Epoch would freeze, with its Project's
    /// Pinned Documents.
    async fn conversation_snapshot(
        &self,
        conversation_id: &str,
        variant: PromptVariant,
    ) -> Result<EpochSnapshot> {
        let mut agents = self.agent_manager.list();
        if variant == PromptVariant::Operator {
            let project_agents: HashSet<String> = sqlx::query_scalar(
                "SELECT agent_id FROM project_team_members UNION SELECT agent_id FROM project_pm",
            )
            .fetch_all(self.pool.as_ref())
            .await?
            .into_iter()
            .collect();
            agents.retain(|agent| !project_agents.contains(&agent.name));
        }
        let mut snapshot = prompt_snapshot(
            &self.config,
            self.memory.as_ref(),
            self.skill_manager.as_ref(),
            self.session_ctx.as_ref(),
            agents,
            variant,
        )
        .await;
        let project = self
            .conversation
            .get_conversation(conversation_id)
            .await
            .ok()
            .and_then(|conversation| conversation.project_id);
        if let Some(project) = project {
            match self.pins.layer(&project).await {
                Ok(pinned) => snapshot.layers.pinned = pinned,
                Err(error) => tracing::warn!(project, "pinned documents: {error}"),
            }
        }
        Ok(snapshot)
    }

    pub(crate) async fn conversation_epoch(&self, conversation_id: &str) -> Result<Epoch> {
        let fresh = self
            .conversation_snapshot(conversation_id, PromptVariant::Operator)
            .await?;
        self.epochs
            .conversation_epoch(conversation_id, PromptVariant::Operator, fresh)
            .await
    }

    /// Applies pending changes to a conversation now.
    pub async fn refresh_conversation_epoch(&self, conversation_id: &str) -> Result<EpochRefresh> {
        self.conversation.get_conversation(conversation_id).await?;
        let binding = self.epochs.conversation_binding(conversation_id).await?;
        let variant = binding
            .as_ref()
            .map_or(PromptVariant::Operator, |binding| binding.variant);
        let fresh = self.conversation_snapshot(conversation_id, variant).await?;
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
            .await?;
        Ok(EpochStatus {
            pending_changes: fresh.digest() != binding.epoch.digest,
            epoch_id: Some(binding.epoch.id),
        })
    }

    /// Compares a conversation's bound Epoch with the prompt snapshot that
    /// would be used at its next boundary, without binding or storing it.
    pub async fn conversation_epoch_diff(&self, conversation_id: &str) -> Result<EpochDiff> {
        let binding = self
            .epochs
            .conversation_binding(conversation_id)
            .await?
            .ok_or_else(|| rushdino_common::AppError::NotFound("conversation epoch".into()))?;
        let fresh = self
            .conversation_snapshot(conversation_id, binding.variant)
            .await?;
        let pending = Epoch {
            id: "pending".into(),
            digest: fresh.digest(),
            snapshot: fresh,
        };
        Ok(diff::diff(&binding.epoch, &pending))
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
