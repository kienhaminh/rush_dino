//! Epoch boundaries for conversations and Plan runs.
use rushdino_common::{models::Message, Result};

use crate::epoch::{
    prompt_snapshot, Epoch, EpochRefresh, EpochSnapshot, EpochStatus, PromptVariant,
};

impl crate::engine::AgentEngine {
    async fn current_epoch_snapshot(&self, variant: PromptVariant) -> EpochSnapshot {
        let agents = match variant {
            PromptVariant::Operator => self.agent_manager.list(),
            PromptVariant::AgentTurn => Vec::new(),
        };
        prompt_snapshot(
            &self.config,
            self.memory.as_ref(),
            self.skill_manager.as_ref(),
            self.session_ctx.as_ref(),
            agents,
        )
        .await
    }

    pub(crate) async fn conversation_system_message(
        &self,
        conversation_id: &str,
    ) -> Result<Message> {
        let fresh = self.current_epoch_snapshot(PromptVariant::Operator).await;
        Ok(self
            .epochs
            .conversation_epoch(conversation_id, PromptVariant::Operator, fresh)
            .await?
            .system_message())
    }

    /// Applies pending changes to a conversation now.
    pub async fn refresh_conversation_epoch(&self, conversation_id: &str) -> Result<EpochRefresh> {
        self.conversation.get_conversation(conversation_id).await?;
        let binding = self.epochs.conversation_binding(conversation_id).await?;
        let variant = binding
            .as_ref()
            .map_or(PromptVariant::Operator, |binding| binding.variant);
        let fresh = self.current_epoch_snapshot(variant).await;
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
        let fresh = self.current_epoch_snapshot(binding.variant).await;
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
