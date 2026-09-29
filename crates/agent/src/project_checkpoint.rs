use std::{collections::HashSet, future::Future, sync::Arc};

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use tokio::sync::Mutex;

use crate::{conversation::ConversationManager, tools::bash::current_tool_execution_context};

pub(crate) struct ProjectCheckpoint {
    pub conversation: Arc<ConversationManager>,
    pub agent_id: String,
    pub runtime: Arc<crate::runtime::AgentRuntime>,
    pub run_id: String,
    pub saved: Mutex<HashSet<String>>,
}

tokio::task_local! {
    static CHECKPOINT: Arc<ProjectCheckpoint>;
}

pub(crate) async fn within<F: Future>(checkpoint: Arc<ProjectCheckpoint>, future: F) -> F::Output {
    CHECKPOINT.scope(checkpoint, future).await
}

pub(crate) async fn flush(messages: &[Message]) -> Result<()> {
    let Ok(checkpoint) = CHECKPOINT.try_with(Arc::clone) else {
        return Ok(());
    };
    if current_tool_execution_context()
        .is_none_or(|context| context.actor_id != checkpoint.agent_id)
    {
        return Ok(());
    }
    let mut saved = checkpoint.saved.lock().await;
    let compacted = messages
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, message)| {
            if saved.contains(&message.id) {
                return None;
            }
            let summary = crate::compaction::summary_of(message)?;
            let start = messages.iter().skip(index + 2).find(|message| {
                message.role != Role::System && message.is_ephemeral != Some(true)
            })?;
            Some((summary, &start.id))
        });
    let synthetic: HashSet<&str> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| crate::compaction::summary_of(message).is_some())
        .flat_map(|(index, _)| {
            messages
                .iter()
                .skip(index)
                .take(2)
                .map(|message| message.id.as_str())
        })
        .collect();
    for message in messages
        .iter()
        .filter(|message| message.role != Role::System && message.is_ephemeral != Some(true))
    {
        if !saved.contains(&message.id) && !synthetic.contains(message.id.as_str()) {
            checkpoint
                .conversation
                .save_message(&checkpoint.agent_id, message)
                .await?;
            saved.insert(message.id.clone());
        }
    }
    if let Some((summary, start)) = compacted {
        checkpoint
            .conversation
            .compact_context(&checkpoint.agent_id, summary, start)
            .await?;
    }
    saved.extend(synthetic.into_iter().map(str::to_owned));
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
