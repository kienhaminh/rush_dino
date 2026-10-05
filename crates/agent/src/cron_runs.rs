use std::future::Future;

use rushdino_common::{
    models::{ConversationKind, DESKTOP_CONVERSATION_ID},
    AppError, Result,
};

use crate::{conversation::ConversationManager, cron_manager::CronTargetInput};

/// `inspect_plan` decides whether the caller may schedule the named Plan.
pub(crate) async fn validate_target<F, Fut, T>(
    conversation: &ConversationManager,
    target: &CronTargetInput,
    inspect_plan: F,
) -> Result<()>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    match target {
        CronTargetInput::PlanRun { plan_id, .. } => inspect_plan(plan_id.clone()).await.map(|_| ()),
        CronTargetInput::AgentTurn {
            conversation_id: Some(conversation_id),
            ..
        } => validate_agent_turn_conversation(conversation, conversation_id).await,
        CronTargetInput::AgentTurn { .. } => Ok(()),
    }
}

/// A scheduled turn may reuse an agent conversation or name one that does not exist yet.
pub(crate) async fn validate_agent_turn_conversation(
    conversation: &ConversationManager,
    conversation_id: &str,
) -> Result<()> {
    if conversation_id == DESKTOP_CONVERSATION_ID {
        return Err(AppError::Validation(
            "scheduled agent turns cannot target the desktop conversation".into(),
        ));
    }
    match conversation.get_conversation(conversation_id).await {
        Ok(conversation) if conversation.kind == ConversationKind::User => Err(
            AppError::Validation("scheduled agent turns cannot target user conversations".into()),
        ),
        Ok(_) | Err(AppError::NotFound(_)) => Ok(()),
        Err(error) => Err(error),
    }
}
