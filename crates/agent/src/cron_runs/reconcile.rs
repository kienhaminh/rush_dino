use chrono::Utc;
use rushdino_common::{AppError, Result};

use crate::cron_manager::{
    CompleteRunParams, CompleteTaskRunParams, CompleteWorkflowRunParams, CronRunStatus,
    PendingTaskRun, PendingWorkflowRun,
};

use super::CronRuns;

impl CronRuns {
    pub(crate) async fn reconcile_workflow_runs(&self) -> Result<()> {
        let _settling = self.manager.settle_workflow_runs().await;
        for pending in self.manager.pending_task_runs().await? {
            if let Err(error) = self.reconcile_task_run(&pending).await {
                tracing::warn!(job_id = %pending.job_id, run_id = %pending.run_id, %error, "scheduled Task run left pending");
            }
        }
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

    async fn reconcile_task_run(&self, pending: &PendingTaskRun) -> Result<()> {
        let task_id = if let Some(task_id) = &pending.task_id {
            task_id.clone()
        } else {
            let result = match self
                .safety
                .kill_switch
                .guard(
                    self.workflow_broker
                        .start_scheduled_task(&pending.target, &pending.run_id),
                )
                .await
            {
                Err(
                    AppError::Validation(refused)
                    | AppError::NotFound(refused)
                    | AppError::Conflict(refused),
                ) => {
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
            let task_id = result
                .get("taskId")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| AppError::Agent("scheduled Task response omitted taskId".into()))?
                .to_owned();
            self.manager
                .record_task_dispatch(
                    &pending.job_id,
                    &pending.run_id,
                    &task_id,
                    result.get("startError").and_then(serde_json::Value::as_str),
                    Utc::now(),
                )
                .await?;
            task_id
        };
        let detail = self
            .workflow_broker
            .inspect_scheduled_task(&task_id)
            .await?;
        let state = detail
            .get("state")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                AppError::Agent("scheduled Task inspection response omitted state".into())
            })?;
        if state == "draft" {
            let result = self
                .safety
                .kill_switch
                .guard(
                    self.workflow_broker
                        .start_scheduled_task(&pending.target, &pending.run_id),
                )
                .await?;
            if result.get("taskId").and_then(serde_json::Value::as_str) != Some(task_id.as_str()) {
                return Err(AppError::Agent(
                    "scheduled Task replay returned a different taskId".into(),
                ));
            }
            self.manager
                .record_task_dispatch(
                    &pending.job_id,
                    &pending.run_id,
                    &task_id,
                    result.get("startError").and_then(serde_json::Value::as_str),
                    Utc::now(),
                )
                .await?;
            return Ok(());
        }
        if pending.error.is_some() {
            self.manager
                .record_task_dispatch(&pending.job_id, &pending.run_id, &task_id, None, Utc::now())
                .await?;
        }
        if !matches!(state, "completed" | "cancelled") {
            return Ok(());
        }
        let successful = state == "completed";
        let error = (!successful).then_some("scheduled Task was cancelled");
        self.record_outcome(&pending.job_id, &pending.run_id, !successful)
            .await?;
        self.manager
            .complete_task_run(CompleteTaskRunParams {
                job_id: &pending.job_id,
                run_id: &pending.run_id,
                status: if successful {
                    CronRunStatus::Ok
                } else {
                    CronRunStatus::Error
                },
                summary: Some(if successful {
                    "scheduled Task completed"
                } else {
                    "scheduled Task cancelled"
                }),
                error,
                task_id: &task_id,
                now: Utc::now(),
            })
            .await?;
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
