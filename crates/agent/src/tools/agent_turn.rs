//! What an agent turn in an internal conversation needs, and the prompt it runs with.
use std::sync::{Arc, Weak};

use rushdino_providers::Provider;

use crate::{
    agent_manager::AgentManager,
    conversation::ConversationManager,
    engine::AgentConfig,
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
    pub spans: SpanOpener,
}
