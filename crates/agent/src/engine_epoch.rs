//! Epoch boundaries for conversations and Plan runs.
use rushdino_common::{models::Message, Result};

use crate::{
    engine_bootstrap::{resolve_skills_for_prompt, system_prompt_layers},
    epoch::{tool_digest, Epoch, EpochAgent, EpochRefresh, EpochSnapshot, EpochStatus},
};

impl crate::engine::AgentEngine {
    async fn current_epoch_snapshot(&self) -> EpochSnapshot {
        let skills = resolve_skills_for_prompt(self.skill_manager.as_ref()).await;
        let agents = self.agent_manager.list();
        let layers = system_prompt_layers(
            &self.config,
            self.memory.as_ref(),
            skills,
            self.session_ctx.as_ref(),
            &agents,
        );
        let mut agents: Vec<EpochAgent> = agents
            .into_iter()
            .map(|agent| EpochAgent {
                name: agent.name,
                system_prompt: agent.system_prompt,
            })
            .collect();
        agents.sort_by(|a, b| a.name.cmp(&b.name));
        EpochSnapshot {
            layers,
            agents,
            tool_digest: tool_digest(&self.session_ctx.active_definitions()),
        }
    }

    /// The conversation's Epoch for the next request, crossing a boundary when
    /// it has none, the tool set changed, or the scheduled window passed.
    pub(crate) async fn conversation_epoch(&self, conversation_id: &str) -> Result<Epoch> {
        let fresh = self.current_epoch_snapshot().await;
        if let Some((epoch, bound_at)) = self.epochs.conversation_binding(conversation_id).await? {
            let window_passed = self
                .epoch_window
                .and_then(|time| crate::epoch::last_window_start(chrono::Local::now(), time))
                .is_some_and(|start| bound_at < start);
            if epoch.snapshot.tool_digest == fresh.tool_digest && !window_passed {
                return Ok(epoch);
            }
        }
        self.bind_conversation_epoch(conversation_id, fresh).await
    }

    pub(crate) async fn conversation_system_message(
        &self,
        conversation_id: &str,
    ) -> Result<Message> {
        Ok(self
            .conversation_epoch(conversation_id)
            .await?
            .system_message())
    }

    async fn bind_conversation_epoch(
        &self,
        conversation_id: &str,
        snapshot: EpochSnapshot,
    ) -> Result<Epoch> {
        let epoch = self.epochs.capture(snapshot).await?;
        self.epochs
            .bind_conversation(conversation_id, &epoch.id)
            .await?;
        Ok(epoch)
    }

    /// Applies pending changes to a conversation now.
    pub async fn refresh_conversation_epoch(&self, conversation_id: &str) -> Result<EpochRefresh> {
        self.conversation.get_conversation(conversation_id).await?;
        let previous = self
            .epochs
            .conversation_binding(conversation_id)
            .await?
            .map(|(epoch, _)| epoch.id);
        let fresh = self.current_epoch_snapshot().await;
        let epoch = self.bind_conversation_epoch(conversation_id, fresh).await?;
        Ok(EpochRefresh {
            epoch_id: epoch.id,
            previous_epoch_id: previous,
            pending_changes: false,
        })
    }

    pub(crate) async fn rebind_epoch(&self, conversation_id: &str) {
        if let Err(error) = self.refresh_conversation_epoch(conversation_id).await {
            tracing::warn!(conversation_id, "epoch rebind: {error}");
        }
    }

    pub async fn conversation_epoch_status(&self, conversation_id: &str) -> Result<EpochStatus> {
        let Some((epoch, _)) = self.epochs.conversation_binding(conversation_id).await? else {
            return Ok(EpochStatus {
                epoch_id: None,
                pending_changes: false,
            });
        };
        let fresh = self.current_epoch_snapshot().await;
        Ok(EpochStatus {
            pending_changes: fresh.digest() != epoch.digest,
            epoch_id: Some(epoch.id),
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
            .capture(self.current_epoch_snapshot().await)
            .await?;
        self.epochs.bind_plan_run_once(plan_id, &fresh.id).await
    }

    /// Captures the current prompts as an Epoch for a Run being admitted.
    pub async fn capture_run_epoch(&self) -> Result<String> {
        let snapshot = self.current_epoch_snapshot().await;
        Ok(self.epochs.capture(snapshot).await?.id)
    }

    pub async fn plan_run_epoch_id(&self, plan_id: &str) -> Result<Option<String>> {
        self.epochs.plan_run_epoch_id(plan_id).await
    }
}
