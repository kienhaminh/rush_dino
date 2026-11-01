use chrono::Utc;
use rushdino_common::{AppError, Result};

use crate::cron_manager::{
    CompleteRunParams, CompleteWorkflowRunParams, CronRunStatus, PendingWorkflowRun,
};

use super::CronRuns;

impl CronRuns {
    pub(crate) async fn reconcile_workflow_runs(&self) -> Result<()> {
        let _settling = self.manager.settle_workflow_runs().await;
        for pending in self.manager.pending_workflow_runs().await? {
            if let Err(error) = self.reconcile_workflow_run(&pending).await {
                tracing::warn!(
                    job_id = %pending.job_id,
                    run_id = %pending.run_id,
                    %error,
                    "scheduled Workflow run left pending"
                );
            }
        }
        Ok(())
    }

    async fn reconcile_workflow_run(&self, pending: &PendingWorkflowRun) -> Result<()> {
        let workflow_id = if let Some(workflow_id) = &pending.workflow_id {
            workflow_id.clone()
        } else {
            let started = self
                .workflow_broker
                .start_scheduled_workflow(
                    &pending.template_workflow_id,
                    &pending.run_id,
                    pending.input.as_deref(),
                )
                .await;
            let result = match started {
                Err(AppError::Validation(refused) | AppError::NotFound(refused)) => {
                    self.manager
                        .complete_run(CompleteRunParams {
                            job_id: &pending.job_id,
                            run_id: &pending.run_id,
                            status: CronRunStatus::Error,
                            summary: None,
                            error: Some(&refused),
                            session_id: None,
                            workflow_id: None,
                            now: Utc::now(),
                        })
                        .await?;
                    return self
                        .record_outcome(&pending.job_id, &pending.run_id, true)
                        .await;
                }
                other => other?,
            };
            let workflow_id = result
                .get("workflowId")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    AppError::Agent("scheduled Workflow response omitted workflowId".to_owned())
                })?
                .to_owned();
            self.manager
                .record_workflow_dispatch(
                    &pending.job_id,
                    &pending.run_id,
                    &workflow_id,
                    Utc::now(),
                )
                .await?;
            workflow_id
        };
        let detail = self.workflow_broker.inspect_workflow(&workflow_id).await?;
        let Some(state) = detail.get("state").and_then(serde_json::Value::as_str) else {
            return Err(AppError::Agent(
                "scheduled Workflow inspection response omitted state".to_owned(),
            ));
        };
        let terminal = matches!(state, "completed" | "failed" | "cancelled");
        if !terminal {
            return Ok(());
        }
        let attempts = detail["attempts"].as_array().ok_or_else(|| {
            AppError::Agent("scheduled Workflow inspection response omitted attempts".to_owned())
        })?;
        if attempts.iter().any(|attempt| {
            matches!(
                attempt.get("status").and_then(serde_json::Value::as_str),
                Some("running" | "unknown")
            )
        }) {
            return Ok(());
        }
        let reason = detail
            .get("reason")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(state);
        let successful = state == "completed";
        let error = (!successful).then(|| format!("scheduled Workflow ended in {state}: {reason}"));
        self.record_outcome(&pending.job_id, &pending.run_id, !successful)
            .await?;
        self.manager
            .complete_workflow_run(CompleteWorkflowRunParams {
                job_id: &pending.job_id,
                run_id: &pending.run_id,
                status: if successful {
                    CronRunStatus::Ok
                } else {
                    CronRunStatus::Error
                },
                summary: Some(if successful {
                    "scheduled Workflow completed"
                } else {
                    "scheduled Workflow ended without successful verification"
                }),
                error: error.as_deref(),
                workflow_id: &workflow_id,
                now: Utc::now(),
            })
            .await?;
        Ok(())
    }
}
