use chrono::Utc;
use rushdino_common::Result;

use crate::cron_manager::{
    CreateCronJobInput, CronJobRecord, CronRunRecord, CronTargetInput, UpdateCronJobInput,
};
use crate::cron_runs::CronRuns;

impl crate::engine::AgentEngine {
    pub async fn lock_cron_authorization(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.cron_manager.lock_authorization().await
    }

    pub async fn list_cron_jobs(&self) -> Result<Vec<CronJobRecord>> {
        self.cron_manager.list_jobs().await
    }

    pub async fn get_cron_job(&self, id: &str) -> Result<CronJobRecord> {
        self.cron_manager.get_job(id).await
    }

    pub async fn create_cron_job(&self, input: CreateCronJobInput) -> Result<CronJobRecord> {
        self.validate_cron_target(&input.target).await?;
        self.cron_manager.create_job(input).await
    }

    pub async fn update_cron_job(
        &self,
        id: &str,
        input: UpdateCronJobInput,
    ) -> Result<CronJobRecord> {
        if let Some(target) = input.target.as_ref() {
            self.validate_cron_target(target).await?;
        }
        self.cron_manager.update_job(id, input).await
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

    pub async fn pause_cron_job(&self, id: &str) -> Result<CronJobRecord> {
        self.cron_manager.pause_job(id).await
    }

    pub async fn resume_cron_job(&self, id: &str) -> Result<CronJobRecord> {
        self.cron_manager.resume_job(id).await
    }

    pub async fn delete_cron_job(&self, id: &str) -> Result<()> {
        self.cron_manager.delete_job(id).await
    }

    pub async fn list_cron_runs(&self, id: &str, limit: i64) -> Result<Vec<CronRunRecord>> {
        self.cron_manager.list_runs(id, limit).await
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
    ) -> Result<(
        CronJobRecord,
        Option<String>,
        Option<String>,
        Option<String>,
    )> {
        self.run_cron_job_checked(job_id, trigger_kind, None).await
    }

    pub async fn run_cron_job_expected(
        &self,
        job_id: &str,
        trigger_kind: &str,
        expected: &CronTargetInput,
    ) -> Result<(
        CronJobRecord,
        Option<String>,
        Option<String>,
        Option<String>,
    )> {
        self.run_cron_job_checked(job_id, trigger_kind, Some(expected))
            .await
    }

    async fn run_cron_job_checked(
        &self,
        job_id: &str,
        trigger_kind: &str,
        expected: Option<&CronTargetInput>,
    ) -> Result<(
        CronJobRecord,
        Option<String>,
        Option<String>,
        Option<String>,
    )> {
        let mut job = self.cron_manager.get_job(job_id).await?;
        job.claim_token = None;
        if expected.is_some_and(|expected| expected != &job.target) {
            return Err(rushdino_common::AppError::Validation(
                "cron target changed during admission; retry".into(),
            ));
        }
        self.run_cron_job_record(job, trigger_kind).await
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
