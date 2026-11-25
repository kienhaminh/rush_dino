//! What an agent turn in an internal conversation needs, and the prompt it runs with.
use std::sync::{Arc, Weak};

use rushdino_providers::Provider;

use crate::{
    agent_manager::AgentManager,
    conversation::ConversationManager,
    engine::AgentConfig,
    epoch::{prompt_snapshot, EpochSnapshot, EpochStore, PromptVariant},
    memory::MemoryManager,
    skill_manager::SkillManager,
    tool_registry::{SessionToolContext, ToolRegistry},
    tracing::SpanOpener,
};

#[derive(Clone)]
pub struct AgentTurnCtx {
    pub agent_manager: Arc<AgentManager>,
    pub conversation: Arc<ConversationManager>,
    pub provider: Arc<Provider>,
    pub registry: Weak<ToolRegistry>,
    pub session_ctx: Weak<SessionToolContext>,
    pub memory: Arc<MemoryManager>,
    pub skill_manager: Arc<SkillManager>,
    pub config: AgentConfig,
    pub epochs: Arc<EpochStore>,
    pub spans: SpanOpener,
}

pub(crate) async fn agent_turn_snapshot(
    ctx: &AgentTurnCtx,
    session_ctx: &SessionToolContext,
) -> EpochSnapshot {
    let main_bot = ctx.agent_manager.get_main();
    prompt_snapshot(
        &ctx.config,
        ctx.memory.as_ref(),
        ctx.skill_manager.as_ref(),
        session_ctx,
        Some(&main_bot),
        ctx.agent_manager.list(),
        PromptVariant::AgentTurn,
    )
    .await
}
