//! One agent turn in an internal conversation, run from a tool (cron
//! `run_now`, `session_send`).
use std::sync::{Arc, Weak};

use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{types::ChatResponse, Provider};

use crate::{
    conversation::ConversationManager,
    engine::AgentConfig,
    engine_bootstrap::system_message,
    memory::MemoryManager,
    react_loop::run_react_loop,
    skill_manager::SkillManager,
    system_prompt::SkillEntry,
    tool_registry::{SessionToolContext, ToolRegistry},
    tools::bash::{
        current_tool_execution_context, with_tool_execution_context, ToolExecutionContext,
    },
};

#[derive(Clone)]
pub struct AgentTurnCtx {
    pub conversation: Arc<ConversationManager>,
    pub provider: Arc<Provider>,
    pub registry: Weak<ToolRegistry>,
    pub session_ctx: Weak<SessionToolContext>,
    pub memory: Arc<MemoryManager>,
    pub skill_manager: Arc<SkillManager>,
    pub config: AgentConfig,
}

/// Runs `input` in an existing conversation and saves the turn.
pub(crate) async fn run_agent_turn(
    ctx: &AgentTurnCtx,
    conversation_id: &str,
    input: &str,
    origin: crate::spend::Origin,
) -> Result<ChatResponse> {
    let registry = ctx
        .registry
        .upgrade()
        .ok_or_else(|| AppError::Agent("tool registry unavailable".to_owned()))?;
    let session_ctx = ctx
        .session_ctx
        .upgrade()
        .ok_or_else(|| AppError::Agent("session context unavailable".to_owned()))?;
    let mut messages = ctx
        .conversation
        .get_messages(conversation_id)
        .await
        .unwrap_or_default();
    let skills = ctx
        .skill_manager
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|s| SkillEntry {
            name: s.name,
            description: s.description,
        })
        .collect();
    messages.insert(
        0,
        system_message(
            &ctx.config,
            ctx.memory.as_ref(),
            skills,
            session_ctx.as_ref(),
            &[],
        ),
    );
    let old_len = messages.len();
    let user_message = Message::new(Uuid::new_v4().to_string(), Role::User, input.to_owned());
    ctx.conversation
        .save_message(conversation_id, &user_message)
        .await?;
    messages.push(user_message);
    let parent_ctx = current_tool_execution_context().unwrap_or(ToolExecutionContext {
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: 0,
        workspace_override: None,
        parent_context: None,
        ws_event_tx: None,
    });
    let tool_ctx = ToolExecutionContext {
        conversation_id: Some(conversation_id.to_owned()),
        delegation_depth: parent_ctx.delegation_depth.saturating_add(1),
        ..parent_ctx
    };
    let (response, all_messages, _timing) = crate::spend::rescope(
        origin,
        Some(conversation_id.to_owned()),
        with_tool_execution_context(
            tool_ctx,
            run_react_loop(
                ctx.provider.clone(),
                registry,
                session_ctx,
                messages,
                &ctx.config,
                None,
                None,
                None,
            ),
        ),
    )
    .await?;
    for message in all_messages.iter().skip(old_len + 1) {
        ctx.conversation
            .save_message(conversation_id, message)
            .await?;
    }
    Ok(response)
}
