use std::future::Future;

use chrono::Utc;
use rushdino_common::{
    models::{ConversationKind, DESKTOP_CONVERSATION_ID},
    AppError, Result,
};

use crate::{
    conversation::ConversationManager,
    cron_manager::{CompleteRunParams, CronJobRecord, CronManager, CronRunStatus, CronTargetInput},
    safety::{AutoPause, ItemKind},
};

/// What a cron run's target produced once it started.
pub(crate) struct CronDispatch {
    pub session_id: Option<String>,
    pub plan_id: Option<String>,
    pub summary: &'static str,
}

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

/// Closes a run's receipt. A started Plan is settled when it ends; every other
/// run, manual or scheduled, counts toward the job's auto-pause unless the
/// spend cap stopped it.
pub(crate) async fn settle(
    manager: &CronManager,
    auto_pause: &AutoPause,
    job_id: &str,
    run_id: &str,
    execution: &Result<CronDispatch>,
) -> Result<CronJobRecord> {
    let now = Utc::now();
    if let Ok(CronDispatch {
        plan_id: Some(plan_id),
        ..
    }) = execution
    {
        manager
            .record_plan_dispatch(job_id, run_id, plan_id, now)
            .await?;
        return manager.get_job(job_id).await;
    }
    let error = execution.as_ref().err().map(ToString::to_string);
    let updated = manager
        .complete_run(CompleteRunParams {
            job_id,
            run_id,
            status: if execution.is_ok() {
                CronRunStatus::Ok
            } else {
                CronRunStatus::Error
            },
            summary: execution.as_ref().ok().map(|dispatch| dispatch.summary),
            error: error.as_deref(),
            session_id: execution
                .as_ref()
                .ok()
                .and_then(|dispatch| dispatch.session_id.as_deref()),
            plan_id: None,
            now,
        })
        .await?;
    if matches!(execution, Err(AppError::BudgetExceeded(_))) {
        return Ok(updated);
    }
    record_outcome(manager, auto_pause, job_id, run_id, execution.is_err()).await?;
    manager.get_job(job_id).await
}

/// Kill-switch and budget blocks are not failures.
pub(crate) async fn record_outcome(
    manager: &CronManager,
    auto_pause: &AutoPause,
    job_id: &str,
    run_id: &str,
    failed: bool,
) -> Result<()> {
    let kind = ItemKind::CronJob;
    if !failed {
        return auto_pause.record_success(kind, job_id).await;
    }
    if auto_pause.record_failure(kind, job_id, run_id).await? {
        manager.pause_job(job_id).await?;
    }
    Ok(())
}
