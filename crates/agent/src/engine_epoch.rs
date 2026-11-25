//! Epoch boundaries for conversations.
use rushdino_common::models::{Message, DESKTOP_CONVERSATION_ID};
use rushdino_common::Result;

use crate::{
    agent_manager::AgentTemplate,
    conversation_completion::TurnCompletion,
    epoch::{prompt_snapshot, Epoch, EpochSnapshot, EpochStatus, PromptVariant},
    tool_registry::SessionToolContext,
};

impl crate::engine::AgentEngine {
    pub(crate) async fn current_epoch_snapshot(
        &self,
        variant: PromptVariant,
    ) -> Result<EpochSnapshot> {
        let mut snapshot = self
            .epoch_snapshot_with(variant, &self.main_tooling(), self.agent_manager.list())
            .await?;
        crate::dreaming::records::add_agent_guidance(&self.pool, true, &mut snapshot).await?;
        Ok(snapshot)
    }

    /// Agent definitions appear in Main's prompt too.
    async fn listed_agents(&self, variant: PromptVariant) -> Vec<AgentTemplate> {
        let _ = variant;
        self.agent_manager.list()
    }

    async fn epoch_snapshot_with(
        &self,
        variant: PromptVariant,
        tools: &SessionToolContext,
        agents: Vec<AgentTemplate>,
    ) -> Result<EpochSnapshot> {
        let main_bot = self.agent_manager.get_main();
        let mut snapshot = prompt_snapshot(
            &self.config,
            self.memory.as_ref(),
            self.skill_manager.as_ref(),
            tools,
            Some(&main_bot),
            agents,
            variant,
        )
        .await;
        snapshot.layers.guidance =
            crate::dreaming::records::global_guidance_section(&self.pool, "main").await?;
        Ok(snapshot)
    }

    /// The prompt a conversation's next Epoch would freeze, with, for a background session,
    /// the tools of its kind of action.
    pub(crate) async fn conversation_snapshot(
        &self,
        conversation_id: &str,
        variant: PromptVariant,
    ) -> Result<EpochSnapshot> {
        let tools = self
            .background_kind(conversation_id)
            .await?
            .map(|kind| self.background_tooling(kind));
        let agents = self.listed_agents(variant).await;
        let mut snapshot = match &tools {
            Some(tools) => self.epoch_snapshot_with(variant, tools, agents).await,
            None if conversation_id == DESKTOP_CONVERSATION_ID => {
                self.epoch_snapshot_with(variant, &self.session_ctx.for_main_chat(), agents)
                    .await
            }
            None => {
                self.epoch_snapshot_with(variant, &self.main_tooling(), agents)
                    .await
            }
        }?;
        let conversation = self.conversation.get_conversation(conversation_id).await?;
        crate::dreaming::records::add_agent_guidance(&self.pool, true, &mut snapshot).await?;
        if let Some(body) = self.pinned_instructions().section().await? {
            snapshot.layers.pinned_instructions = crate::pinned_instructions::titled(&body);
        }
        if conversation.source == "background" {
            snapshot.layers.l1_static.push_str("\n\nYou are executing a UI action in a dedicated background session. Complete the requested work and report its result in this session. This is separate from the operator's Main conversation.");
        }
        Ok(snapshot)
    }

    pub(crate) async fn conversation_epoch(&self, conversation_id: &str) -> Result<Epoch> {
        let variant = PromptVariant::Operator;
        if let Some(binding) = self.epochs.conversation_binding(conversation_id).await? {
            if binding.variant == variant {
                return Ok(binding.epoch);
            }
        }
        self.retire_bootstrap();
        let fresh = self.conversation_snapshot(conversation_id, variant).await?;
        self.epochs
            .conversation_epoch(conversation_id, variant, fresh)
            .await
    }

    /// Main's basic tools (ADR 0045).
    pub(crate) fn main_tooling(&self) -> std::sync::Arc<crate::tool_registry::SessionToolContext> {
        std::sync::Arc::new(self.session_ctx.for_main())
    }

    /// BOOTSTRAP.md leaves the home only when a new Epoch is frozen, so a bound prompt never changes under a conversation.
    pub(crate) fn retire_bootstrap(&self) {
        if crate::engine_bootstrap::onboarding_done(&self.memory) {
            self.memory.delete_named("BOOTSTRAP.md");
        }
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
                self.retire_bootstrap();
                Ok(Some((
                    PromptVariant::Operator,
                    self.conversation_snapshot(conversation_id, PromptVariant::Operator)
                        .await?,
                )))
            })
            .await
    }

    /// The conversation's bound Epoch; with `check_pending`, also whether its next Epoch would differ.
    pub async fn conversation_epoch_status(
        &self,
        conversation_id: &str,
        check_pending: bool,
    ) -> Result<EpochStatus> {
        let Some(binding) = self.epochs.conversation_binding(conversation_id).await? else {
            return Ok(EpochStatus {
                epoch_id: None,
                pending_changes: check_pending.then_some(false),
            });
        };
        let pending_changes = if check_pending {
            let generation = self.pending_epoch_cache.generation();
            let cached = self
                .pending_epoch_cache
                .read(conversation_id, &binding.epoch.id);
            if let Some(pending) = cached {
                Some(pending)
            } else {
                let fresh = self
                    .conversation_snapshot(conversation_id, binding.variant)
                    .await?;
                let pending = binding.epoch.digest != fresh.digest();
                self.pending_epoch_cache.store(
                    conversation_id,
                    &binding.epoch.id,
                    generation,
                    pending,
                );
                Some(pending)
            }
        } else {
            None
        };
        Ok(EpochStatus {
            pending_changes,
            epoch_id: Some(binding.epoch.id),
        })
    }
}
