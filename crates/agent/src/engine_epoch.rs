//! Epoch boundaries for conversations and Workflow runs.
use rushdino_common::models::Message;
use rushdino_common::Result;

use crate::{
    agent_manager::AgentTemplate,
    conversation_completion::TurnCompletion,
    dreaming::DreamScope,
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

    /// Global agent definitions are reusable from every Project and appear in Main's prompt too.
    async fn listed_agents(&self, variant: PromptVariant) -> Vec<AgentTemplate> {
        let _ = variant;
        self.agent_manager.list()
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
        snapshot.layers.guidance = self.guidance_section(None).await;
        snapshot
    }

    /// The prompt a Project Main session's next turn would freeze: Project Main's tools, the
    /// Project's context and its own Guidance only.
    pub(crate) async fn project_main_snapshot(&self, project: &str) -> EpochSnapshot {
        let tools = self.session_ctx.for_project_main();
        let agents = self.agent_manager.list();
        match crate::project_context::main_snapshot(
            &self.config,
            self.memory.as_ref(),
            self.skill_manager.as_ref(),
            &tools,
            agents.clone(),
            &self.pool,
            project,
        )
        .await
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::warn!(project, "Project context: {error}");
                prompt_snapshot(
                    &self.config,
                    self.memory.as_ref(),
                    self.skill_manager.as_ref(),
                    &tools,
                    agents,
                    PromptVariant::Operator,
                )
                .await
            }
        }
    }

    /// The approved Guidance a conversation carries: Main's, then `project`'s own when it is a
    /// Project's conversation. No other Project's Guidance reaches it.
    async fn guidance_section(&self, project: Option<&str>) -> String {
        let mut items = match crate::dreaming::records::active_guidance(
            &self.pool,
            &DreamScope::Global,
        )
        .await
        {
            Ok(items) => items,
            Err(error) => {
                tracing::warn!("approved guidance unavailable: {error}");
                Vec::new()
            }
        };
        if let Some(project) = project {
            match crate::dreaming::records::project_guidance(&self.pool, project).await {
                Ok(own) => items.extend(own),
                Err(error) => tracing::warn!(project, "Project guidance unavailable: {error}"),
            }
        }
        crate::dreaming::records::guidance_section(items.iter().map(|item| item.text.as_str()))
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
        let project = conversation
            .as_ref()
            .and_then(|conversation| conversation.project_id.as_deref());
        if project.is_some() {
            snapshot.layers.guidance = self.guidance_section(project).await;
        }
        if let Some(body) = self.pinned_section(project).await {
            snapshot.layers.pinned_instructions = crate::pinned_instructions::titled(&body);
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
                // Upgrade changed prompt contracts once without clearing history.
                if crate::project_context::needs_instruction_upgrade(
                    &binding.epoch.snapshot.layers.project_context,
                ) || crate::system_prompt::needs_main_response_upgrade(
                    &binding.epoch.snapshot.layers,
                ) || crate::system_prompt::needs_safety_upgrade(&binding.epoch.snapshot.layers)
                    || (self.background_kind(conversation_id).await?.is_none()
                        && self
                            .session_ctx
                            .active_definitions()
                            .iter()
                            .any(|tool| tool.name == "task")
                        && !binding
                            .epoch
                            .snapshot
                            .layers
                            .l1_static
                            .contains("## Task processing"))
                    || (self.background_kind(conversation_id).await?.is_none()
                        && self
                            .session_ctx
                            .active_definitions()
                            .iter()
                            .any(|tool| tool.name == "skill_search")
                        && !binding
                            .epoch
                            .snapshot
                            .layers
                            .l2_slow
                            .contains("## Skill discovery"))
                {
                    let fresh = self.conversation_snapshot(conversation_id, variant).await;
                    return self
                        .epochs
                        .rebind_conversation(conversation_id, variant, fresh)
                        .await;
                }
                return Ok(binding.epoch);
            }
        }
        self.retire_bootstrap();
        let fresh = self.conversation_snapshot(conversation_id, variant).await;
        self.epochs
            .conversation_epoch(conversation_id, variant, fresh)
            .await
    }

    /// BOOTSTRAP.md leaves the home only when a new Epoch is frozen, so a bound prompt never changes under a conversation.
    fn retire_bootstrap(&self) {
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
        let project: Option<String> =
            sqlx::query_scalar("SELECT project_id FROM work_project_context WHERE work_id=?")
                .bind(workflow_id)
                .fetch_optional(self.pool.as_ref())
                .await?;
        let id = self.capture_project_run_epoch(project.as_deref()).await?;
        let fresh = self.epochs.epoch(&id).await?;
        self.epochs
            .bind_workflow_run_once(workflow_id, &fresh.id)
            .await
    }

    /// Captures the current prompts as an Epoch for a Run being admitted.
    pub async fn capture_run_epoch(&self) -> Result<String> {
        self.capture_project_run_epoch(None).await
    }

    /// Captures a Run's Epoch with global Guidance and, for `project`, its context and Guidance.
    pub async fn capture_project_run_epoch(&self, project: Option<&str>) -> Result<String> {
        let mut snapshot = self.current_epoch_snapshot(PromptVariant::Operator).await;
        if let Some(project) = project {
            snapshot.layers.project_context =
                crate::project_context::snapshot(&self.pool, self.memory.root(), project).await?;
            snapshot.layers.guidance = self.guidance_section(Some(project)).await;
        }
        Ok(self.epochs.capture(snapshot).await?.id)
    }

    pub async fn workflow_run_epoch_id(&self, workflow_id: &str) -> Result<Option<String>> {
        self.epochs.workflow_run_epoch_id(workflow_id).await
    }
}
