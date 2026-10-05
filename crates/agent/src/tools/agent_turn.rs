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
    agent_manager::AgentManager,
    conversation::ConversationManager,
    engine::AgentConfig,
    epoch::{history_ids, prompt_snapshot, EpochSnapshot, EpochStore, PromptVariant},
    memory::MemoryManager,
    react_loop::run_react_loop,
    skill_manager::SkillManager,
    tool_registry::{SessionToolContext, ToolRegistry},
    tools::bash::{
        current_tool_execution_context, with_tool_execution_context, ToolExecutionContext,
    },
    tracing::{Purpose, SpanOpener, SpanStart},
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

/// Runs `input` in an existing conversation and saves the turn.
pub(crate) async fn run_agent_turn(
    ctx: &AgentTurnCtx,
    conversation_id: &str,
    input: &str,
    origin: crate::spend::Origin,
    span: SpanStart<'_>,
) -> Result<ChatResponse> {
    let ctx = AgentTurnCtx {
        provider: crate::model_choice::current_provider().unwrap_or_else(|| ctx.provider.clone()),
        ..ctx.clone()
    };
    let conversation = ctx.conversation.get_conversation(conversation_id).await?;
    crate::project_scope::within(
        Some(crate::project_scope::of_conversation(
            conversation.project_id,
        )),
        run_scoped_agent_turn(&ctx, conversation_id, input, origin, span),
    )
    .await
}

async fn run_scoped_agent_turn(
    ctx: &AgentTurnCtx,
    conversation_id: &str,
    input: &str,
    origin: crate::spend::Origin,
    span: SpanStart<'_>,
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
    let fresh = agent_turn_snapshot(ctx, &session_ctx).await;
    let epoch = ctx
        .epochs
        .conversation_epoch(conversation_id, PromptVariant::AgentTurn, fresh)
        .await?;
    messages.insert(0, epoch.system_message());
    let persisted = history_ids(&messages);
    let user_message = Message::new(Uuid::new_v4().to_string(), Role::User, input.to_owned());
    let user_message_id = user_message.id.clone();
    ctx.conversation
        .save_message(conversation_id, &user_message)
        .await?;
    messages.push(user_message);
    let parent_ctx = current_tool_execution_context().unwrap_or(ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    });
    let tool_ctx = ToolExecutionContext {
        conversation_id: Some(conversation_id.to_owned()),
        delegation_depth: parent_ctx.delegation_depth.saturating_add(1),
        ..parent_ctx
    };
    let trace = ctx.spans.nested(span);
    trace.bind_epoch(&epoch.id);
    let purpose = match origin {
        crate::spend::Origin::Cron => Purpose::Cron,
        crate::spend::Origin::Inbox => Purpose::Inbox,
        _ => Purpose::AgentTurn,
    };
    let result = crate::spend::rescope(
        origin,
        Some(conversation_id.to_owned()),
        with_tool_execution_context(
            tool_ctx,
            crate::tracing::purpose::within(
                purpose,
                Box::pin(run_react_loop(
                    ctx.provider.clone(),
                    registry,
                    session_ctx,
                    messages,
                    &ctx.config,
                    None,
                    None,
                    Some(&trace),
                )),
            ),
        ),
    )
    .await;
    match &result {
        Ok((response, _, _)) => trace.finish_ok(Some(&response.content)),
        Err(err) => trace.finish_error(Some(&err.to_string())),
    }
    let (response, all_messages, _timing) = result?;
    let dropped: Vec<String> = persisted
        .into_iter()
        .filter(|id| !all_messages.iter().any(|m| &m.id == id))
        .collect();
    if !dropped.is_empty() {
        ctx.conversation
            .delete_messages_by_ids(conversation_id, &dropped)
            .await?;
        if let Some(session_ctx) = ctx.session_ctx.upgrade() {
            let fresh = agent_turn_snapshot(ctx, &session_ctx).await;
            ctx.epochs
                .rebind_conversation(conversation_id, PromptVariant::AgentTurn, fresh)
                .await?;
        }
    }
    let start = all_messages
        .iter()
        .position(|m| m.id == user_message_id)
        .map_or(all_messages.len(), |i| i + 1);
    for message in &all_messages[start..] {
        ctx.conversation
            .save_message(conversation_id, message)
            .await?;
    }
    Ok(response)
}

pub(crate) async fn agent_turn_snapshot(
    ctx: &AgentTurnCtx,
    session_ctx: &SessionToolContext,
) -> EpochSnapshot {
    let mut snapshot = prompt_snapshot(
        &ctx.config,
        ctx.memory.as_ref(),
        ctx.skill_manager.as_ref(),
        session_ctx,
        ctx.agent_manager.list(),
        PromptVariant::AgentTurn,
    )
    .await;
    if let Err(error) = ctx
        .epochs
        .with_learning(&mut snapshot, PromptVariant::AgentTurn)
        .await
    {
        tracing::warn!("learning guidance unavailable: {error}");
    }
    snapshot
}
