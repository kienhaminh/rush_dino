mod reconcile;
mod trace;

use std::{future::Future, sync::Arc};

use chrono::Utc;
use rushdino_common::{
    models::{ConversationKind, DESKTOP_CONVERSATION_ID},
    AppError, Result,
};
use rushdino_providers::Provider;

use crate::{
    conversation::ConversationManager,
    cron_manager::{CompleteRunParams, CronJobRecord, CronManager, CronRunStatus, CronTargetInput},
    safety::{ItemKind, Safety},
    spend::{Origin, SpendLedger, SpendScope},
    system_broker::SharedSystemBroker,
    tracing::{FailureClass, SpanOpener, TraceContext},
};

pub(crate) struct CronDispatch {
    pub session_id: Option<String>,
    pub workflow_id: Option<String>,
    pub reply: Option<String>,
    summary: &'static str,
}

pub(crate) struct CronRunOutcome {
    pub job: CronJobRecord,
    pub dispatch: Result<CronDispatch>,
}

pub(crate) struct CronTurnAdmission {
    pub provider: Arc<Provider>,
    pub model: String,
}

pub(crate) enum CronTraceSource {
    Root(SpanOpener),
    Nested(SpanOpener),
}

#[derive(Clone)]
pub(crate) struct CronRuns {
    manager: Arc<CronManager>,
    conversation: Arc<ConversationManager>,
    workflow_broker: SharedSystemBroker,
    spend: Arc<SpendLedger>,
    safety: Arc<Safety>,
}

impl CronRuns {
    pub(crate) fn new(
        manager: Arc<CronManager>,
        conversation: Arc<ConversationManager>,
        workflow_broker: SharedSystemBroker,
        spend: Arc<SpendLedger>,
        safety: Arc<Safety>,
    ) -> Self {
        Self {
            manager,
            conversation,
            workflow_broker,
            spend,
            safety,
        }
    }

    pub(crate) async fn run<F, Fut>(
        &self,
        job: CronJobRecord,
        trigger_kind: &str,
        source: CronTraceSource,
        admission: Option<Result<CronTurnAdmission>>,
        run_turn: F,
    ) -> Result<CronRunOutcome>
    where
        F: FnOnce(String, String, Arc<TraceContext>) -> Fut,
        Fut: Future<Output = Result<String>>,
    {
        let _settling = match &job.target {
            CronTargetInput::WorkflowRun { .. } => Some(self.manager.settle_workflow_runs().await),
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
            CronTargetInput::WorkflowRun { .. } => None,
        };
        let run_id = self
            .manager
            .begin_run(&job.id, trigger_kind, Utc::now())
            .await?;
        let nested = matches!(&source, CronTraceSource::Nested(_));
        let trace = trace::open(source, &job, &run_id, trigger_kind, session_id.as_deref());
        let scope = SpendScope::new(self.spend.clone(), Origin::Cron, Some(job.id.clone()));
        let execution = self
            .safety
            .kill_switch
            .guard(crate::spend::scoped(
                scope,
                crate::tracing::scope::within(Some(&trace), async {
                    match &job.target {
                        CronTargetInput::WorkflowRun { workflow_id, input } => {
                            let result = self
                                .workflow_broker
                                .start_scheduled_workflow(workflow_id, &run_id, input.as_deref())
                                .await?;
                            let workflow_id = result
                                .get("workflowId")
                                .and_then(serde_json::Value::as_str)
                                .ok_or_else(|| {
                                    AppError::Agent(
                                        "scheduled Workflow response omitted workflowId".to_owned(),
                                    )
                                })?
                                .to_owned();
                            Ok(CronDispatch {
                                session_id: None,
                                workflow_id: Some(workflow_id),
                                reply: None,
                                summary: "scheduled Workflow started",
                            })
                        }
                        CronTargetInput::AgentTurn { message, title, .. } => {
                            let admission = admission.ok_or_else(|| {
                                AppError::Agent("cron turn admission is unavailable".to_owned())
                            })??;
                            if crate::spend::precheck_with_model(
                                &self.spend,
                                Origin::Cron,
                                &admission.provider,
                                &admission.model,
                            )
                            .await?
                                == crate::spend::Decision::Deny
                            {
                                trace.record_control(
                                    "spend_cap_reached",
                                    crate::spend::BUDGET_EXCEEDED,
                                    serde_json::json!({"decision": "deny", "origin": "cron"}),
                                );
                                return Err(crate::spend::budget_exceeded());
                            }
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
                            let reply = Box::pin(run_turn(
                                conversation_id.clone(),
                                message.clone(),
                                trace.clone(),
                            ))
                            .await?;
                            Ok(CronDispatch {
                                session_id: Some(conversation_id),
                                workflow_id: None,
                                reply: Some(reply),
                                summary: "agent turn completed",
                            })
                        }
                    }
                }),
            ))
            .await;
        trace::finish(&trace, &execution, nested);
        let job = self.settle(&job.id, &run_id, &execution).await?;
        Ok(CronRunOutcome {
            job,
            dispatch: execution,
        })
    }

    async fn settle(
        &self,
        job_id: &str,
        run_id: &str,
        execution: &Result<CronDispatch>,
    ) -> Result<CronJobRecord> {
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
    } else if matches!(error, AppError::BudgetExceeded(_)) {
        Some((
            FailureClass::BudgetExceeded,
            "skipped: daily spend cap reached",
        ))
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
