mod reconcile;
mod trace;

use std::{future::Future, sync::Arc};

use chrono::Utc;
use rushdino_common::{
    models::{ConversationKind, DESKTOP_CONVERSATION_ID},
    AppError, Result,
};

use crate::{
    conversation::ConversationManager,
    cron_manager::{CompleteRunParams, CronJobRecord, CronManager, CronRunStatus, CronTargetInput},
    safety::{ItemKind, Safety},
    system_broker::SharedSystemBroker,
    tracing::{FailureClass, Purpose, SpanOpener, TraceContext},
};

pub(crate) struct CronDispatch {
    pub session_id: Option<String>,
    pub workflow_id: Option<String>,
    pub task_id: Option<String>,
    start_error: Option<String>,
    summary: &'static str,
}

pub(crate) struct CronRunOutcome {
    pub job: CronJobRecord,
    pub dispatch: Result<CronDispatch>,
}

#[derive(Clone)]
pub(crate) struct CronRuns {
    manager: Arc<CronManager>,
    conversation: Arc<ConversationManager>,
    workflow_broker: SharedSystemBroker,
    safety: Arc<Safety>,
}

impl CronRuns {
    pub(crate) fn new(
        manager: Arc<CronManager>,
        conversation: Arc<ConversationManager>,
        workflow_broker: SharedSystemBroker,
        safety: Arc<Safety>,
    ) -> Self {
        Self {
            manager,
            conversation,
            workflow_broker,
            safety,
        }
    }

    pub(crate) async fn run<F, Fut>(
        &self,
        job: CronJobRecord,
        trigger_kind: &str,
        opener: SpanOpener,
        admission: Option<Result<()>>,
        run_turn: F,
    ) -> Result<CronRunOutcome>
    where
        F: FnOnce(String, String, Arc<TraceContext>) -> Fut,
        Fut: Future<Output = Result<String>>,
    {
        let _settling = match &job.target {
            CronTargetInput::WorkflowRun { .. } | CronTargetInput::Task { .. } => {
                Some(self.manager.settle_workflow_runs().await)
            }
            CronTargetInput::AgentTurn {
                conversation_id, ..
            } => {
                if let Some(id) = conversation_id {
                    validate_agent_turn_conversation(&self.conversation, id).await?;
                }
                None
            }
        };
        let session_id = match &job.target {
            CronTargetInput::AgentTurn {
                conversation_id, ..
            } => Some(
                conversation_id
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            ),
            CronTargetInput::WorkflowRun { .. } | CronTargetInput::Task { .. } => None,
        };
        let run_id = self
            .manager
            .begin_run_expected(
                &job.id,
                trigger_kind,
                Utc::now(),
                Some(&job.target),
                job.claim_token.as_deref(),
            )
            .await?;
        let trace = trace::open(opener, &job, &run_id, trigger_kind);
        let kill = self.safety.kill_switch.clone();
        let execution = self
            .safety
            .kill_switch
            .guard(crate::tracing::purpose::within(
                Purpose::Cron,
                crate::safety::guarded::killable(
                    kill,
                    crate::tracing::scope::within(Some(&trace), async {
                        match &job.target {
                            CronTargetInput::Task { .. } => {
                                let target = serde_json::to_value(&job.target)
                                    .map_err(|e| AppError::Agent(e.to_string()))?;
                                let result = self
                                    .workflow_broker
                                    .start_scheduled_task(&target, &run_id)
                                    .await?;
                                let task_id = result
                                    .get("taskId")
                                    .and_then(serde_json::Value::as_str)
                                    .ok_or_else(|| {
                                        AppError::Agent(
                                            "scheduled Task response omitted taskId".into(),
                                        )
                                    })?
                                    .to_owned();
                                Ok(CronDispatch {
                                    session_id: None,
                                    workflow_id: None,
                                    task_id: Some(task_id),
                                    start_error: result
                                        .get("startError")
                                        .and_then(serde_json::Value::as_str)
                                        .map(str::to_owned),
                                    summary: "scheduled Task created",
                                })
                            }
                            CronTargetInput::WorkflowRun { .. } => Err(AppError::Validation(
                                "Workflow schedules must be reconfigured as Task schedules".into(),
                            )),
                            CronTargetInput::AgentTurn { message, title, .. } => {
                                admission.ok_or_else(|| {
                                    AppError::Agent("cron turn admission is unavailable".to_owned())
                                })??;
                                let conversation_id = session_id.ok_or_else(|| {
                                    AppError::Agent(
                                        "cron conversation identity is unavailable".to_owned(),
                                    )
                                })?;
                                match self.conversation.get_conversation(&conversation_id).await {
                                    Err(AppError::NotFound(_)) => {
                                        self.conversation
                                            .create_agent_conversation_with_id(
                                                &conversation_id,
                                                title.as_deref().unwrap_or("Scheduled task"),
                                            )
                                            .await?;
                                    }
                                    Err(error) => return Err(error),
                                    Ok(_) => {}
                                }
                                Box::pin(run_turn(
                                    conversation_id.clone(),
                                    message.clone(),
                                    trace.clone(),
                                ))
                                .await?;
                                Ok(CronDispatch {
                                    session_id: Some(conversation_id),
                                    workflow_id: None,
                                    task_id: None,
                                    start_error: None,
                                    summary: "agent turn completed",
                                })
                            }
                        }
                    }),
                ),
            ))
            .await;
        trace::finish(&trace, &execution);
        let job = self
            .settle(&job.id, &run_id, &job.target, &execution)
            .await?;
        Ok(CronRunOutcome {
            job,
            dispatch: execution,
        })
    }

    async fn settle(
        &self,
        job_id: &str,
        run_id: &str,
        target: &CronTargetInput,
        execution: &Result<CronDispatch>,
    ) -> Result<CronJobRecord> {
        if let Ok(CronDispatch {
            task_id: Some(task_id),
            start_error,
            ..
        }) = execution
        {
            self.manager
                .record_task_dispatch(job_id, run_id, task_id, start_error.as_deref(), Utc::now())
                .await?;
            return self.manager.get_job(job_id).await;
        }
        if matches!(target, CronTargetInput::Task { .. })
            && matches!(execution, Err(e) if !matches!(e, AppError::Validation(_) | AppError::NotFound(_) | AppError::Conflict(_)))
        {
            return self.manager.get_job(job_id).await;
        }
        if let Ok(CronDispatch {
            workflow_id: Some(workflow_id),
            ..
        }) = execution
        {
            self.manager
                .record_workflow_dispatch(job_id, run_id, workflow_id, Utc::now())
                .await?;
            return self.manager.get_job(job_id).await;
        }
        let blocked = execution.as_ref().err().and_then(block_reason);
        let error = execution.as_ref().err().map(ToString::to_string);
        let updated = self
            .manager
            .complete_run(CompleteRunParams {
                job_id,
                run_id,
                status: if blocked.is_some() {
                    CronRunStatus::Blocked
                } else if execution.is_ok() {
                    CronRunStatus::Ok
                } else {
                    CronRunStatus::Error
                },
                summary: blocked
                    .map(|(_, summary)| summary)
                    .or_else(|| execution.as_ref().ok().map(|dispatch| dispatch.summary)),
                error: error.as_deref(),
                session_id: execution
                    .as_ref()
                    .ok()
                    .and_then(|dispatch| dispatch.session_id.as_deref()),
                workflow_id: None,
                now: Utc::now(),
            })
            .await?;
        if blocked.is_some() {
            return Ok(updated);
        }
        self.record_outcome(job_id, run_id, execution.is_err())
            .await?;
        self.manager.get_job(job_id).await
    }

    async fn record_outcome(&self, job_id: &str, run_id: &str, failed: bool) -> Result<()> {
        let kind = ItemKind::CronJob;
        if !failed {
            return self.safety.auto_pause.record_success(kind, job_id).await;
        }
        if self
            .safety
            .auto_pause
            .record_failure(kind, job_id, run_id)
            .await?
        {
            self.manager.pause_job(job_id).await?;
        }
        Ok(())
    }
}

fn block_reason(error: &AppError) -> Option<(FailureClass, &'static str)> {
    if crate::safety::is_halted(error) {
        Some((FailureClass::Killed, "skipped: kill switch engaged"))
    } else {
        None
    }
}

/// `inspect_workflow` decides whether the caller may schedule the named Workflow.
pub(crate) async fn validate_target<F, Fut, T>(
    conversation: &ConversationManager,
    target: &CronTargetInput,
    inspect_workflow: F,
) -> Result<()>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    match target {
        CronTargetInput::WorkflowRun { workflow_id, .. } => {
            inspect_workflow(workflow_id.clone()).await.map(|_| ())
        }
        CronTargetInput::AgentTurn {
            conversation_id: Some(conversation_id),
            ..
        } => validate_agent_turn_conversation(conversation, conversation_id).await,
        CronTargetInput::AgentTurn { .. } | CronTargetInput::Task { .. } => Ok(()),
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
