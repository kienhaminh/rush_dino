use std::{collections::HashSet, future::Future, sync::Arc};

use rushdino_common::{models::Message, AppError, Result};
use tokio::sync::Mutex;

use crate::{
    conversation::ConversationManager,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    tools::bash::current_tool_execution_context,
};

pub(crate) struct ProjectCheckpoint {
    pub conversation: Arc<ConversationManager>,
    pub actor_id: String,
    pub session_id: String,
    pub runtime: Arc<crate::runtime::AgentRuntime>,
    pub run_id: String,
    pub saved: Mutex<HashSet<String>>,
}

tokio::task_local! {
    static CHECKPOINT: Arc<ProjectCheckpoint>;
    static CHECKPOINT_SUPPRESSED: bool;
}

pub(crate) async fn within<F: Future>(checkpoint: Arc<ProjectCheckpoint>, future: F) -> F::Output {
    CHECKPOINT.scope(checkpoint, future).await
}

pub(crate) async fn without_checkpoint<F: Future>(future: F) -> F::Output {
    CHECKPOINT_SUPPRESSED.scope(true, future).await
}

pub(crate) async fn flush(messages: &[Message]) -> Result<()> {
    if CHECKPOINT_SUPPRESSED
        .try_with(|suppressed| *suppressed)
        .unwrap_or(false)
    {
        return Ok(());
    }
    let Ok(checkpoint) = CHECKPOINT.try_with(Arc::clone) else {
        return Ok(());
    };
    if current_tool_execution_context()
        .is_none_or(|context| context.actor_id != checkpoint.actor_id)
    {
        return Ok(());
    }
    let mut saved = checkpoint.saved.lock().await;
    let opening_ids = saved.iter().cloned().collect::<Vec<_>>();
    checkpoint
        .conversation
        .complete_turn(
            &checkpoint.session_id,
            TurnCompletion {
                notification_run: None,
                opening_ids: &opening_ids,
                messages,
                transcript: TranscriptPolicy::Preserve {
                    suppressed_reply: None,
                },
            },
            std::future::ready(Ok(None)),
        )
        .await?;
    saved.extend(crate::epoch::history_ids(messages));
    if checkpoint
        .runtime
        .get_run(&checkpoint.run_id)
        .await?
        .abort_requested
    {
        return Err(AppError::Validation("Project run was aborted".into()));
    }
    Ok(())
}
