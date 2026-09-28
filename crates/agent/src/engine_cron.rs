use chrono::Utc;
use rushdino_common::{
    models::{ConversationKind, DESKTOP_CONVERSATION_ID},
    AppError, Result,
};

use crate::cron_manager::{
    CompletePlanRunParams, CompleteRunParams, CreateCronJobInput, CronJobRecord, CronRunRecord,
    CronRunStatus, CronTargetInput, PendingPlanRun, UpdateCronJobInput,
};

impl crate::engine::AgentEngine {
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
        match target {
            CronTargetInput::PlanRun { plan_id, .. } => {
                let _ = self.plan_broker.inspect_plan(plan_id).await?;
                Ok(())
            }
            CronTargetInput::AgentTurn {
                conversation_id, ..
            } => {
                if let Some(conversation_id) = conversation_id {
                    self.validate_agent_turn_conversation(conversation_id)
                        .await?;
                }
                Ok(())
            }
        }
    }

    async fn validate_agent_turn_conversation(&self, conversation_id: &str) -> Result<()> {
        if conversation_id == DESKTOP_CONVERSATION_ID {
            return Err(AppError::Validation(
                "scheduled agent turns cannot target the desktop conversation".into(),
            ));
        }
        match self.conversation.get_conversation(conversation_id).await {
            Ok(conversation) if conversation.kind == ConversationKind::User => {
                Err(AppError::Validation(
                    "scheduled agent turns cannot target user conversations".into(),
                ))
            }
            Ok(_) | Err(AppError::NotFound(_)) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub async fn pause_cron_job(&self, id: &str) -> Result<CronJobRecord> {
        self.cron_manager.pause_job(id).await
    }

    pub async fn resume_cron_job(&self, id: &str) -> Result<CronJobRecord> {
        self.cron_manager.resume_job(id).await
    }

    async fn record_cron_outcome(&self, job_id: &str, run_id: &str, failed: bool) -> Result<()> {
        let kind = crate::safety::ItemKind::CronJob;
        if !failed {
            return self.safety.auto_pause.record_success(kind, job_id).await;
        }
        if self
            .safety
            .auto_pause
            .record_failure(kind, job_id, run_id)
            .await?
        {
            self.cron_manager.pause_job(job_id).await?;
        }
        Ok(())
    }

    pub async fn delete_cron_job(&self, id: &str) -> Result<()> {
        self.cron_manager.delete_job(id).await
    }

    pub async fn list_cron_runs(&self, id: &str, limit: i64) -> Result<Vec<CronRunRecord>> {
        self.cron_manager.list_runs(id, limit).await
    }

    pub async fn claim_due_cron_jobs(&self, limit: i64) -> Result<Vec<CronJobRecord>> {
        self.reconcile_scheduled_plan_runs().await?;
        self.cron_manager.claim_due_jobs(limit, Utc::now()).await
    }

    async fn reconcile_scheduled_plan_runs(&self) -> Result<()> {
        let _settling = self.cron_manager.settle_plan_runs().await;
        for pending in self.cron_manager.pending_plan_runs().await? {
            if let Err(error) = self.reconcile_plan_run(&pending).await {
                tracing::warn!(
                    job_id = %pending.job_id,
                    run_id = %pending.run_id,
                    %error,
                    "scheduled Plan run left pending"
                );
            }
        }
        Ok(())
    }

    async fn reconcile_plan_run(&self, pending: &PendingPlanRun) -> Result<()> {
        let plan_id = if let Some(plan_id) = &pending.plan_id {
            plan_id.clone()
        } else {
            let started = self
                .plan_broker
                .start_scheduled_plan(
                    &pending.template_plan_id,
                    &pending.run_id,
                    pending.input.as_deref(),
                )
                .await;
            let result = match started {
                Err(AppError::Validation(refused) | AppError::NotFound(refused)) => {
                    self.cron_manager
                        .complete_run(CompleteRunParams {
                            job_id: &pending.job_id,
                            run_id: &pending.run_id,
                            status: CronRunStatus::Error,
                            summary: None,
                            error: Some(&refused),
                            session_id: None,
                            plan_id: None,
                            now: Utc::now(),
                        })
                        .await?;
                    return self
                        .record_cron_outcome(&pending.job_id, &pending.run_id, true)
                        .await;
                }
                other => other?,
            };
            let plan_id = result
                .get("planId")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    AppError::Agent("scheduled Plan response omitted planId".to_owned())
                })?
                .to_owned();
            self.cron_manager
                .record_plan_dispatch(&pending.job_id, &pending.run_id, &plan_id, Utc::now())
                .await?;
            plan_id
        };
        let detail = self.plan_broker.inspect_plan(&plan_id).await?;
        let Some(state) = detail.get("state").and_then(serde_json::Value::as_str) else {
            return Err(AppError::Agent(
                "scheduled Plan inspection response omitted state".to_owned(),
            ));
        };
        let terminal = matches!(state, "completed" | "failed" | "cancelled");
        if !terminal {
            return Ok(());
        }
        let attempts = detail["attempts"].as_array().ok_or_else(|| {
            AppError::Agent("scheduled Plan inspection response omitted attempts".to_owned())
        })?;
        if attempts.iter().any(|attempt| {
            matches!(
                attempt.get("status").and_then(serde_json::Value::as_str),
                Some("running" | "unknown")
            )
        }) {
            // A terminal graph can still be waiting for an unresolved provider
            // attempt. Keep the cron receipt open until an operator resolves it.
            return Ok(());
        }
        let reason = detail
            .get("reason")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(state);
        let successful = state == "completed";
        let error = (!successful).then(|| format!("scheduled Plan ended in {state}: {reason}"));
        self.record_cron_outcome(&pending.job_id, &pending.run_id, !successful)
            .await?;
        self.cron_manager
            .complete_plan_run(CompletePlanRunParams {
                job_id: &pending.job_id,
                run_id: &pending.run_id,
                status: if successful {
                    CronRunStatus::Ok
                } else {
                    CronRunStatus::Error
                },
                summary: Some(if successful {
                    "scheduled Plan completed"
                } else {
                    "scheduled Plan ended without successful verification"
                }),
                error: error.as_deref(),
                plan_id: &plan_id,
                now: Utc::now(),
            })
            .await?;
        Ok(())
    }

    pub async fn run_cron_job(
        &self,
        job_id: &str,
        trigger_kind: &str,
    ) -> Result<(CronJobRecord, Option<String>, Option<String>)> {
        let job = self.cron_manager.get_job(job_id).await?;
        let _settling = match &job.target {
            CronTargetInput::PlanRun { .. } => Some(self.cron_manager.settle_plan_runs().await),
            CronTargetInput::AgentTurn {
                conversation_id, ..
            } => {
                if let Some(id) = conversation_id {
                    self.validate_agent_turn_conversation(id).await?;
                }
                None
            }
        };

        let run_id = self
            .cron_manager
            .begin_run(job_id, trigger_kind, Utc::now())
            .await?;
        let trace = self.open_cron_trace(&job, &run_id, trigger_kind);
        if self.safety.kill_switch.engaged() {
            return self.block_cron_run(job_id, &run_id, &trace).await;
        }
        if crate::spend::precheck(&self.spend, crate::spend::Origin::Cron, &self.provider).await?
            == crate::spend::Decision::Deny
        {
            let reason = crate::spend::budget_exceeded().to_string();
            trace.record_control(
                "spend_cap_reached",
                crate::spend::BUDGET_EXCEEDED,
                serde_json::json!({"decision": "deny", "origin": "cron"}),
            );
            trace.finish(
                crate::tracing::SpanStatus::Error,
                Some(crate::tracing::FailureClass::BudgetExceeded),
                None,
                Some(&reason),
            );
            let updated = self
                .cron_manager
                .complete_run(CompleteRunParams {
                    job_id,
                    run_id: &run_id,
                    status: CronRunStatus::Blocked,
                    summary: Some("skipped: daily spend cap reached"),
                    error: Some(&reason),
                    session_id: None,
                    plan_id: None,
                    now: Utc::now(),
                })
                .await?;
            return Ok((updated, None, None));
        }
        let scope = crate::spend::SpendScope::new(
            self.spend.clone(),
            crate::spend::Origin::Cron,
            Some(job_id.to_owned()),
        );
        let execution: Result<(Option<String>, Option<String>, &'static str)> = self
            .safety
            .kill_switch
            .guard(crate::spend::scoped(scope, async {
                match &job.target {
                    CronTargetInput::PlanRun { plan_id, input } => {
                        let result = self
                            .plan_broker
                            .start_scheduled_plan(plan_id, &run_id, input.as_deref())
                            .await?;
                        let launched_plan_id = result
                            .get("planId")
                            .and_then(serde_json::Value::as_str)
                            .ok_or_else(|| {
                                AppError::Agent("scheduled Plan response omitted planId".to_owned())
                            })?
                            .to_owned();
                        Ok((None, Some(launched_plan_id), "scheduled Plan started"))
                    }
                    CronTargetInput::AgentTurn {
                        message,
                        conversation_id,
                        title,
                        ..
                    } => {
                        let conversation = if let Some(existing_id) = conversation_id.clone() {
                            existing_id
                        } else {
                            let id = uuid::Uuid::new_v4().to_string();
                            self.conversation
                                .create_agent_conversation_with_id(
                                    &id,
                                    title.as_deref().unwrap_or("Scheduled task"),
                                )
                                .await?;
                            id
                        };
                        let _ = self
                            .chat_traced(&conversation, message, Some(trace.clone()))
                            .await?;
                        Ok((Some(conversation), None, "agent turn completed"))
                    }
                }
            }))
            .await;
        if execution.as_ref().is_err_and(crate::safety::is_halted) {
            return self.block_cron_run(job_id, &run_id, &trace).await;
        }

        let error_message = execution.as_ref().err().map(ToString::to_string);
        match &execution {
            Ok((_, plan_id, summary)) => trace.finish_ok(Some(&match plan_id {
                Some(plan_id) => format!("{summary}: {plan_id}"),
                None => (*summary).to_owned(),
            })),
            Err(_) => trace.finish_error(error_message.as_deref()),
        }
        let now = Utc::now();
        let (session_id, plan_id, summary) = match &execution {
            Ok((session_id, plan_id, summary)) => {
                (session_id.as_deref(), plan_id.as_deref(), Some(*summary))
            }
            Err(_) => (None, None, None),
        };
        let updated = if let Some(plan_id) = plan_id.filter(|_| execution.is_ok()) {
            self.cron_manager
                .record_plan_dispatch(job_id, &run_id, plan_id, now)
                .await?;
            self.cron_manager.get_job(job_id).await?
        } else {
            self.cron_manager
                .complete_run(CompleteRunParams {
                    job_id,
                    run_id: &run_id,
                    status: if execution.is_ok() {
                        CronRunStatus::Ok
                    } else {
                        CronRunStatus::Error
                    },
                    summary,
                    error: error_message.as_deref(),
                    session_id,
                    plan_id: None,
                    now,
                })
                .await?
        };
        let over_budget = matches!(execution, Err(AppError::BudgetExceeded(_)));
        let updated = if (plan_id.is_none() || execution.is_err()) && !over_budget {
            self.record_cron_outcome(job_id, &run_id, execution.is_err())
                .await?;
            self.cron_manager.get_job(job_id).await?
        } else {
            updated
        };

        let (session_id, plan_id, _) = execution?;
        Ok((updated, session_id, plan_id))
    }

    async fn block_cron_run(
        &self,
        job_id: &str,
        run_id: &str,
        trace: &crate::tracing::TraceContext,
    ) -> Result<(CronJobRecord, Option<String>, Option<String>)> {
        let reason = crate::safety::halted().to_string();
        trace.finish(
            crate::tracing::SpanStatus::Error,
            Some(crate::tracing::FailureClass::Killed),
            None,
            Some(&reason),
        );
        let updated = self
            .cron_manager
            .complete_run(CompleteRunParams {
                job_id,
                run_id,
                status: CronRunStatus::Blocked,
                summary: Some("skipped: kill switch engaged"),
                error: Some(&reason),
                session_id: None,
                plan_id: None,
                now: Utc::now(),
            })
            .await?;
        Ok((updated, None, None))
    }

    fn open_cron_trace(
        &self,
        job: &CronJobRecord,
        run_id: &str,
        trigger_kind: &str,
    ) -> std::sync::Arc<crate::tracing::TraceContext> {
        let input = match &job.target {
            CronTargetInput::AgentTurn { message, .. } => Some(message.as_str()),
            CronTargetInput::PlanRun { .. } => None,
        };
        let name = format!("cron: {}", job.name);
        crate::tracing::TraceContext::root(
            self.tracer.clone(),
            uuid::Uuid::new_v4().to_string(),
            self.trace_identity(),
            crate::tracing::SpanStart {
                input_excerpt: input,
                attributes: Some(serde_json::json!({
                    "cronJobId": job.id,
                    "cronJobName": job.name,
                    "cronRunId": run_id,
                    "trigger": trigger_kind,
                })),
                attribution: crate::tracing::Attribution {
                    cron_job_id: Some(job.id.clone()),
                    ..Default::default()
                },
                ..crate::tracing::SpanStart::new(crate::tracing::SpanKind::Request, &name)
            },
        )
    }
}
