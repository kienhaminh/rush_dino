//! What an agent turn in an internal conversation needs, and the prompt it runs with.
use std::sync::{Arc, Weak};

use rushdino_providers::Provider;

use crate::{
    agent_manager::AgentManager,
    conversation::ConversationManager,
    engine::AgentConfig,
    skill_manager::SkillManager,
    tool_registry::{SessionToolContext, ToolRegistry},
    tracing::SpanOpener,
};

#[derive(Clone)]
pub struct AgentTurnCtx {
    pub memory_jev: Option<Arc<crate::jev::JevClient>>,
    pub agent_manager: Arc<AgentManager>,
    pub conversation: Arc<ConversationManager>,
    pub provider: Arc<Provider>,
    pub skills: Arc<SkillManager>,
    pub registry: Weak<ToolRegistry>,
    pub session_ctx: Weak<SessionToolContext>,
    pub config: AgentConfig,
    pub spans: SpanOpener,
    /// Asks the user a question for a turn; a routine turn asks through it at its step limit.
    pub operator: Option<crate::system_broker::SharedUserInputBroker>,
    /// Optional hydrator that attaches multimodal user files directly onto turn 1.
    pub attachment_hydrator: Option<Arc<dyn crate::media::hydrate::AttachmentHydrator>>,
}
