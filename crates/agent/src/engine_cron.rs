use chrono::Utc;
use rushdino_common::{AppError, Result};

use crate::caller::{self, Caller};
use crate::cron_manager::{
    CreateCronJobInput, CronJobRecord, CronRunRecord, CronTargetInput, UpdateCronJobInput,
};
use crate::cron_runs::CronRuns;

impl crate::engine::AgentEngine {
    pub async fn list_cron_jobs(&self, caller: Option<&Caller>) -> Result<Vec<CronJobRecord>> {
        Ok(self
            .cron_manager
            .list_jobs()
            .await?
            .into_iter()
            .filter(|job| ensure_cron_visible(&job.target, caller).is_ok())
            .collect())
    }

    pub async fn get_cron_job(
        &self,
        id: &str,
        caller: Option<&Caller>,
    ) -> Result<(CronJobRecord, Vec<CronRunRecord>)> {
        let _guard = self.cron_manager.lock_authorization().await;
        let job = self.cron_manager.get_job(id).await?;
        ensure_cron_visible(&job.target, caller)?;
        let runs = visible_cron_runs(self.cron_manager.list_runs(id, 20).await?, caller);
        Ok((job, runs))
    }

    pub async fn create_cron_job(
        &self,
        input: CreateCronJobInput,
        caller: Option<&Caller>,
    ) -> Result<CronJobRecord> {
        let _guard = self.cron_manager.lock_authorization().await;
        self.authorize_cron_target(&input.target, caller).await?;
        self.validate_cron_target(&input.target).await?;
        self.cron_manager.create_job(input).await
    }

    pub async fn update_cron_job(
        &self,
        id: &str,
        input: UpdateCronJobInput,
        caller: Option<&Caller>,
    ) -> Result<CronJobRecord> {
        let _guard = self.cron_manager.lock_authorization().await;
        let existing = self.cron_manager.get_job(id).await?;
        self.authorize_cron_target(&existing.target, caller).await?;
        if let Some(target) = input.target.as_ref() {
            self.authorize_cron_target(target, caller).await?;
            self.validate_cron_target(target).await?;
        }
        self.cron_manager.update_job(id, input).await
    }

    async fn authorize_cron_target(
        &self,
        target: &CronTargetInput,
        caller: Option<&Caller>,
    ) -> Result<()> {
        match target {
            CronTargetInput::Task { project_id, .. } => {
                caller::may_control(caller, "Tasks")?;
                if let Some(caller) = caller {
                    caller.permission_policy.ensure_supported()?;
                }
                caller::bind_project(caller, Some(project_id))?;
            }
            CronTargetInput::AgentTurn {
                conversation_id, ..
            } => {
                if caller.and_then(|caller| caller.project.as_ref()).is_some() {
                    let project = match conversation_id {
                        Some(id) => match self.conversation.get_conversation(id).await {
                            Ok(conversation) => conversation.project_id,
                            Err(AppError::NotFound(_)) => None,
                            Err(error) => return Err(error),
                        },
                        None => None,
                    };
                    match project.as_deref() {
                        Some(project) => {
                            caller::bind_project(caller, Some(project))?;
                        }
                        None => caller::outside_project(caller, "controlling a general cron job")?,
                    }
                }
            }
            CronTargetInput::WorkflowRun { .. } => {
                caller::outside_project(caller, "controlling a legacy Workflow schedule")?;
            }
        }
        Ok(())
    }

    async fn validate_cron_target(&self, target: &CronTargetInput) -> Result<()> {
        if matches!(target, CronTargetInput::Task { .. }) {
            let value = serde_json::to_value(target)
                .map_err(|e| rushdino_common::AppError::Agent(e.to_string()))?;
            return self.workflow_broker.validate_scheduled_task(&value).await;
        }
        crate::cron_runs::validate_target(&self.conversation, target, |workflow_id| async move {
            self.workflow_broker.inspect_workflow(&workflow_id).await
        })
        .await
    }

    pub async fn pause_cron_job(&self, id: &str, caller: Option<&Caller>) -> Result<CronJobRecord> {
        let _guard = self.cron_manager.lock_authorization().await;
        self.authorize_cron_target(&self.cron_manager.get_job(id).await?.target, caller)
            .await?;
        self.cron_manager.pause_job(id).await
    }

    pub async fn resume_cron_job(
        &self,
        id: &str,
        caller: Option<&Caller>,
    ) -> Result<CronJobRecord> {
        let _guard = self.cron_manager.lock_authorization().await;
        self.authorize_cron_target(&self.cron_manager.get_job(id).await?.target, caller)
            .await?;
        self.cron_manager.resume_job(id).await
    }

    pub async fn delete_cron_job(&self, id: &str, caller: Option<&Caller>) -> Result<()> {
        let _guard = self.cron_manager.lock_authorization().await;
        self.authorize_cron_target(&self.cron_manager.get_job(id).await?.target, caller)
            .await?;
        self.cron_manager.delete_job(id).await
    }

    pub async fn list_cron_runs(
        &self,
        id: &str,
        limit: i64,
        caller: Option<&Caller>,
    ) -> Result<Vec<CronRunRecord>> {
        let _guard = self.cron_manager.lock_authorization().await;
        ensure_cron_visible(&self.cron_manager.get_job(id).await?.target, caller)?;
        Ok(visible_cron_runs(
            self.cron_manager.list_runs(id, limit).await?,
            caller,
        ))
    }

    pub async fn recover_cron_claims(&self) -> Result<()> {
        self.cron_manager.recover_claims().await
    }

    pub async fn claim_due_cron_jobs(&self, limit: i64) -> Result<Vec<CronJobRecord>> {
        self.cron_runs().reconcile_workflow_runs().await?;
        self.cron_manager.claim_due_jobs(limit, Utc::now()).await
    }

    fn cron_runs(&self) -> CronRuns {
        CronRuns::new(
            self.cron_manager.clone(),
            self.conversation.clone(),
            self.workflow_broker.clone(),
            self.safety.clone(),
        )
    }

    pub async fn run_cron_job(
        &self,
        job_id: &str,
        trigger_kind: &str,
        caller: Option<&Caller>,
    ) -> Result<(
        CronJobRecord,
        Option<String>,
        Option<String>,
        Option<String>,
    )> {
        let job = {
            let _guard = self.cron_manager.lock_authorization().await;
            let mut job = self.cron_manager.get_job(job_id).await?;
            self.authorize_cron_target(&job.target, caller).await?;
            job.claim_token = None;
            job
        };
        // Dispatch checks the authorized target atomically at begin_run_expected; do not hold
        // the admission lock across provider work.
        let result = self.run_cron_job_record(job, trigger_kind).await?;
        ensure_cron_visible(&result.0.target, caller)?;
        Ok(result)
    }

    pub async fn run_claimed_cron_job(
        &self,
        job: CronJobRecord,
    ) -> Result<(
        CronJobRecord,
        Option<String>,
        Option<String>,
        Option<String>,
    )> {
        let token = job.claim_token.clone().ok_or_else(|| {
            rushdino_common::AppError::Validation("cron job has no scheduler claim".into())
        })?;
        let job_id = job.id.clone();
        let result = self.run_cron_job_record(job, "schedule").await;
        if result.is_err() {
            if let Err(error) = self.cron_manager.release_claim(&job_id, &token).await {
                tracing::warn!(%job_id, %error, "failed to release cron claim");
            }
        }
        result
    }

    async fn run_cron_job_record(
        &self,
        job: CronJobRecord,
        trigger_kind: &str,
    ) -> Result<(
        CronJobRecord,
        Option<String>,
        Option<String>,
        Option<String>,
    )> {
        let selected = match &job.target {
            CronTargetInput::AgentTurn { .. } => Some(
                self.safety
                    .kill_switch
                    .guard(async { Ok(self.background.runtime().await) })
                    .await,
            ),
            CronTargetInput::WorkflowRun { .. } | CronTargetInput::Task { .. } => None,
        };
        let identity = selected
            .as_ref()
            .and_then(|selected| selected.as_ref().ok())
            .map(|choice| choice.trace_identity())
            .unwrap_or_else(|| self.trace_identity());
        let (admission, choice) = match selected {
            Some(Ok(choice)) => (Some(Ok(())), Some(choice)),
            Some(Err(error)) => (Some(Err(error)), None),
            None => (None, None),
        };
        let outcome = self
            .cron_runs()
            .run(
                job,
                trigger_kind,
                crate::tracing::SpanOpener::new(self.tracer.clone(), identity),
                admission,
                |conversation_id, message, trace| async move {
                    let choice = choice.ok_or_else(|| {
                        rushdino_common::AppError::Agent(
                            "cron turn model choice is unavailable".to_owned(),
                        )
                    })?;
                    self.chat_traced_with_choice(&conversation_id, &message, Some(trace), choice)
                        .await
                        .map(|response| response.content)
                },
            )
            .await?;
        match outcome.dispatch {
            Ok(dispatch) => Ok((
                outcome.job,
                dispatch.session_id,
                dispatch.workflow_id,
                dispatch.task_id,
            )),
            Err(error) if crate::safety::is_halted(&error) => Ok((outcome.job, None, None, None)),
            Err(error) => Err(error),
        }
    }
}

fn ensure_cron_visible(target: &CronTargetInput, caller: Option<&Caller>) -> Result<()> {
    // Non-Task schedule definitions deliberately keep ADR 0063's broad read access.
    // Reading a definition never grants permission to mutate or dispatch it.
    if let CronTargetInput::Task { project_id, .. } = target {
        caller::ensure_sees(caller, Some(project_id), "Cron job")?;
    }
    Ok(())
}

fn visible_cron_runs(runs: Vec<CronRunRecord>, caller: Option<&Caller>) -> Vec<CronRunRecord> {
    runs.into_iter()
        .filter(|run| match &run.visibility_project {
            Some(Some(project)) => caller::sees(caller, Some(project)),
            Some(None) => true,
            None => caller.and_then(|caller| caller.project.as_ref()).is_none(),
        })
        .collect()
}
