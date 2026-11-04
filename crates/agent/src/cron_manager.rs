use std::sync::Arc;

use chrono::{DateTime, Duration, Local, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{time::parse_rfc3339, AppError, Result};

use crate::cron_expr::CronExpr;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CronJobState {
    Active,
    Paused,
    Running,
    Error,
}

impl CronJobState {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Running => "running",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CronScheduleInput {
    Every { interval_seconds: i64 },
    At { run_at: String },
    Cron { expr: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CronTargetInput {
    AgentTurn {
        message: String,
        conversation_id: Option<String>,
        title: Option<String>,
        agent_id: Option<String>,
    },
    Task {
        project_id: String,
        title: String,
        request: String,
        criteria: Vec<String>,
        workflow_id: String,
    },
    WorkflowRun {
        workflow_id: String,
        input: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCronJobInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub schedule: CronScheduleInput,
    pub target: CronTargetInput,
    pub enabled: Option<bool>,
    pub timezone: Option<String>,
    pub reentrant: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCronJobInput {
    pub name: Option<String>,
    pub description: Option<String>,
    pub schedule: Option<CronScheduleInput>,
    pub target: Option<CronTargetInput>,
    pub enabled: Option<bool>,
    pub timezone: Option<String>,
    pub reentrant: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CronJobRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub schedule: CronScheduleInput,
    pub timezone: Option<String>,
    pub target: CronTargetInput,
    pub enabled: bool,
    pub reentrant: bool,
    pub state: CronJobState,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip)]
    pub claim_token: Option<String>,
    #[serde(flatten, default)]
    pub health: crate::safety::ItemHealth,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CronRunStatus {
    Running,
    Ok,
    Error,
    Blocked,
}

impl CronRunStatus {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ok => "ok",
            Self::Error => "error",
            Self::Blocked => "blocked",
        }
    }
}

/// Parameters for completing a cron job run.
pub struct CompleteRunParams<'a> {
    pub job_id: &'a str,
    pub run_id: &'a str,
    pub status: CronRunStatus,
    pub summary: Option<&'a str>,
    pub error: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub workflow_id: Option<&'a str>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CronRunRecord {
    pub id: String,
    pub job_id: String,
    pub status: CronRunStatus,
    pub trigger_kind: String,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub session_id: Option<String>,
    pub workflow_id: Option<String>,
    pub task_id: Option<String>,
    pub project_id: Option<String>,
    #[serde(skip)]
    pub visibility_project: Option<Option<String>>,
    pub started_at: String,
    pub completed_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingWorkflowRun {
    pub job_id: String,
    pub run_id: String,
    pub template_workflow_id: String,
    pub workflow_id: Option<String>,
    pub input: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingTaskRun {
    pub job_id: String,
    pub run_id: String,
    pub target: serde_json::Value,
    pub task_id: Option<String>,
    pub error: Option<String>,
}

pub(crate) struct CompleteWorkflowRunParams<'a> {
    pub job_id: &'a str,
    pub run_id: &'a str,
    pub status: CronRunStatus,
    pub summary: Option<&'a str>,
    pub error: Option<&'a str>,
    pub workflow_id: &'a str,
    pub now: DateTime<Utc>,
}

pub(crate) struct CompleteTaskRunParams<'a> {
    pub job_id: &'a str,
    pub run_id: &'a str,
    pub status: CronRunStatus,
    pub summary: Option<&'a str>,
    pub error: Option<&'a str>,
    pub task_id: &'a str,
    pub now: DateTime<Utc>,
}

const SELECT_JOBS: &str = "SELECT id, name, description, schedule_kind, schedule_payload, timezone, \
    target_kind, target_payload, enabled, reentrant, state, last_run_at, next_run_at, last_error, \
    created_at, updated_at, cron_jobs.claim_token, consecutive_failures, failing_run_ids, paused_reason, paused_at \
    FROM cron_jobs LEFT JOIN (SELECT item_id, consecutive_failures, failing_run_ids, paused_reason, \
    paused_at FROM auto_pause WHERE item_kind = 'cron_job') ON item_id = cron_jobs.id";

#[derive(Clone)]
pub struct CronManager {
    pool: Arc<SqlitePool>,
    settling_workflow_runs: Arc<tokio::sync::Mutex<()>>,
    authorization: Arc<tokio::sync::Mutex<()>>,
}

impl CronManager {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            settling_workflow_runs: Arc::default(),
            authorization: Arc::default(),
        }
    }

    pub async fn lock_authorization(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.authorization.lock().await
    }

    /// Held while Workflow run receipts are started or reconciled, so no receipt
    /// is settled twice.
    pub(crate) async fn settle_workflow_runs(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.settling_workflow_runs.lock().await
    }

    pub async fn list_jobs(&self) -> Result<Vec<CronJobRecord>> {
        let rows = sqlx::query(&format!("{SELECT_JOBS} ORDER BY updated_at DESC"))
            .fetch_all(self.pool.as_ref())
            .await?;
        rows.into_iter().map(map_cron_job).collect()
    }

    pub async fn get_job(&self, id: &str) -> Result<CronJobRecord> {
        let row = sqlx::query(&format!("{SELECT_JOBS} WHERE id = ?1"))
            .bind(id)
            .fetch_optional(self.pool.as_ref())
            .await?
            .ok_or_else(|| AppError::NotFound(format!("cron job {id} not found")))?;
        map_cron_job(row)
    }

    pub async fn create_job(&self, input: CreateCronJobInput) -> Result<CronJobRecord> {
        validate_job_name(&input.name)?;
        validate_schedule(&input.schedule)?;
        validate_target(&input.target)?;
        reject_legacy_target(&input.target)?;

        let now = Utc::now();
        let id = Uuid::new_v4().to_string();
        let timezone = input.timezone.unwrap_or_else(detect_system_timezone);
        let next_run_at = compute_next_run_at(&input.schedule, &timezone, now)?;
        let state = if input.enabled.unwrap_or(true) {
            CronJobState::Active
        } else {
            CronJobState::Paused
        };

        sqlx::query(
            r#"
            INSERT INTO cron_jobs (
                id, name, description, schedule_kind, schedule_payload, timezone, target_kind, target_payload, work_id,
                enabled, reentrant, state, last_run_at, next_run_at, last_error, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, NULL, ?14, ?15)
            "#,
        )
        .bind(&id)
        .bind(input.name.trim())
        .bind(input.description.trim())
        .bind(schedule_kind(&input.schedule))
        .bind(serde_json::to_string(&input.schedule).map_err(json_err)?)
        .bind(&timezone)
        .bind(target_kind(&input.target))
        .bind(serde_json::to_string(&input.target).map_err(json_err)?)
        .bind(target_workflow_id(&input.target))
        .bind(i64::from(input.enabled.unwrap_or(true)))
        .bind(i64::from(input.reentrant.unwrap_or(false)))
        .bind(state.as_str())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;

        self.get_job(&id).await
    }

    pub async fn update_job(&self, id: &str, input: UpdateCronJobInput) -> Result<CronJobRecord> {
        let existing = self.get_job(id).await?;
        let schedule = input.schedule.unwrap_or(existing.schedule.clone());
        if let Some(target) = input.target.as_ref() {
            reject_legacy_target(target)?;
        }
        let target = input.target.unwrap_or(existing.target.clone());
        let name = input.name.unwrap_or(existing.name.clone());
        let description = input.description.unwrap_or(existing.description.clone());
        let enabled = input.enabled.unwrap_or(existing.enabled);
        let timezone = input
            .timezone
            .or(existing.timezone.clone())
            .unwrap_or_else(detect_system_timezone);
        let reentrant = input.reentrant.unwrap_or(existing.reentrant);

        validate_job_name(&name)?;
        validate_schedule(&schedule)?;
        validate_target(&target)?;

        let now = Utc::now();
        let next_run_at = if enabled {
            compute_next_run_at(&schedule, &timezone, now)?
        } else {
            None
        };
        let state = if enabled {
            CronJobState::Active
        } else {
            CronJobState::Paused
        };

        sqlx::query(
            r#"
            UPDATE cron_jobs
            SET name = ?1, description = ?2, schedule_kind = ?3, schedule_payload = ?4, timezone = ?5,
                target_kind = ?6, target_payload = ?7, work_id = ?8, enabled = ?9, reentrant = ?10,
                state = ?11, next_run_at = ?12, updated_at = ?13, claim_token = NULL
            WHERE id = ?14
            "#,
        )
        .bind(name.trim())
        .bind(description.trim())
        .bind(schedule_kind(&schedule))
        .bind(serde_json::to_string(&schedule).map_err(json_err)?)
        .bind(&timezone)
        .bind(target_kind(&target))
        .bind(serde_json::to_string(&target).map_err(json_err)?)
        .bind(target_workflow_id(&target))
        .bind(i64::from(enabled))
        .bind(i64::from(reentrant))
        .bind(state.as_str())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(now.to_rfc3339())
        .bind(id)
        .execute(self.pool.as_ref())
        .await?;
        if enabled && !existing.enabled {
            self.clear_auto_pause(id).await?;
        }

        self.get_job(id).await
    }

    async fn clear_auto_pause(&self, id: &str) -> Result<()> {
        crate::safety::AutoPause::clear(&self.pool, crate::safety::ItemKind::CronJob, id).await
    }

    pub async fn delete_job(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let has_open_task: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM cron_job_runs WHERE job_id=? AND completed_at IS NULL AND json_extract(target_snapshot, '$.kind')='task')",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if has_open_task {
            return Err(AppError::Conflict(
                "resolve the scheduled Task before deleting this automation".into(),
            ));
        }
        let result = sqlx::query("DELETE FROM cron_jobs WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("cron job {id} not found")));
        }
        tx.commit().await?;
        self.clear_auto_pause(id).await
    }

    pub async fn pause_job(&self, id: &str) -> Result<CronJobRecord> {
        self.set_enabled_state(id, false).await
    }

    pub async fn resume_job(&self, id: &str) -> Result<CronJobRecord> {
        self.clear_auto_pause(id).await?;
        self.set_enabled_state(id, true).await
    }

    async fn set_enabled_state(&self, id: &str, enabled: bool) -> Result<CronJobRecord> {
        let job = self.get_job(id).await?;
        let has_open_run: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM cron_job_runs WHERE job_id=? AND completed_at IS NULL)",
        )
        .bind(id)
        .fetch_one(self.pool.as_ref())
        .await?;
        let waiting_for_non_reentrant_workflow_run = enabled && !job.reentrant && has_open_run;
        let timezone = job.timezone.as_deref().unwrap_or("UTC");
        let next_run_at = if enabled && !waiting_for_non_reentrant_workflow_run {
            compute_next_run_at(&job.schedule, timezone, Utc::now())?
        } else {
            None
        };
        let state = if waiting_for_non_reentrant_workflow_run {
            CronJobState::Running
        } else if enabled {
            CronJobState::Active
        } else {
            CronJobState::Paused
        };
        sqlx::query(
            "UPDATE cron_jobs SET enabled = ?1, state = ?2, next_run_at = ?3, updated_at = ?4, claim_token = NULL WHERE id = ?5",
        )
        .bind(i64::from(enabled))
        .bind(state.as_str())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(self.pool.as_ref())
        .await?;
        self.get_job(id).await
    }

    /// Clear scheduler claims left by a previous process without duplicating admitted work.
    pub async fn recover_claims(&self) -> Result<()> {
        sqlx::query("UPDATE cron_jobs SET claim_token=NULL WHERE claim_token IS NOT NULL")
            .execute(self.pool.as_ref())
            .await?;
        sqlx::query("UPDATE cron_jobs SET state=CASE WHEN enabled=1 THEN 'active' ELSE 'paused' END WHERE state='running' AND (NOT EXISTS (SELECT 1 FROM cron_job_runs r WHERE r.job_id=cron_jobs.id AND r.completed_at IS NULL) OR (reentrant != 0 AND NOT EXISTS (SELECT 1 FROM cron_job_runs r WHERE r.job_id=cron_jobs.id AND r.completed_at IS NULL AND CASE json_extract(r.target_snapshot, '$.kind') WHEN 'task' THEN r.task_id IS NULL WHEN 'workflow_run' THEN r.work_id IS NULL ELSE 1 END)))")
            .execute(self.pool.as_ref()).await?;
        Ok(())
    }

    pub async fn claim_due_jobs(
        &self,
        limit: i64,
        now: DateTime<Utc>,
    ) -> Result<Vec<CronJobRecord>> {
        let rows = sqlx::query(&format!(
            "{SELECT_JOBS} WHERE enabled = 1 \
             AND next_run_at IS NOT NULL AND next_run_at <= ?1 AND state != 'running' \
             AND (reentrant != 0 OR NOT EXISTS (SELECT 1 FROM cron_job_runs r WHERE r.job_id=cron_jobs.id AND r.completed_at IS NULL)) \
             ORDER BY next_run_at ASC \
             LIMIT ?2"
        ))
        .bind(now.to_rfc3339())
        .bind(limit)
        .fetch_all(self.pool.as_ref())
        .await?;

        let mut claimed = Vec::new();
        for row in rows {
            let id: Option<String> = row.try_get("id").ok();
            let job = match map_cron_job(row) {
                Ok(job) => job,
                Err(error) => {
                    tracing::warn!(job_id = ?id, %error, "skipping unreadable cron job");
                    continue;
                }
            };
            let token = Uuid::new_v4().to_string();
            let result = sqlx::query(
                "UPDATE cron_jobs SET state='running', updated_at=?1, claim_token=?2 WHERE id=?3 AND state != 'running' AND enabled=1 AND next_run_at IS NOT NULL AND next_run_at <= ?1 AND updated_at=?4 AND (reentrant != 0 OR NOT EXISTS (SELECT 1 FROM cron_job_runs r WHERE r.job_id=cron_jobs.id AND r.completed_at IS NULL))",
            )
            .bind(now.to_rfc3339()).bind(&token).bind(&job.id).bind(&job.updated_at)
            .execute(self.pool.as_ref()).await?;
            if result.rows_affected() == 1 {
                let mut job = job;
                job.state = CronJobState::Running;
                job.updated_at = now.to_rfc3339();
                job.claim_token = Some(token);
                claimed.push(job);
            }
        }
        Ok(claimed)
    }

    pub async fn begin_run(
        &self,
        job_id: &str,
        trigger_kind: &str,
        now: DateTime<Utc>,
    ) -> Result<String> {
        self.begin_run_expected(job_id, trigger_kind, now, None, None)
            .await
    }

    pub(crate) async fn begin_run_expected(
        &self,
        job_id: &str,
        trigger_kind: &str,
        now: DateTime<Utc>,
        expected: Option<&CronTargetInput>,
        claim_token: Option<&str>,
    ) -> Result<String> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT reentrant, state, target_payload, claim_token FROM cron_jobs WHERE id=?",
        )
        .bind(job_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("cron job {job_id} not found")))?;
        if let Some(token) = claim_token {
            if row.get::<Option<String>, _>("claim_token").as_deref() != Some(token) {
                return Err(AppError::Validation(
                    "cron claim is no longer current".into(),
                ));
            }
        }
        let target_payload: String = row.get("target_payload");
        let target: CronTargetInput = serde_json::from_str(&target_payload).map_err(json_err)?;
        if let Err(error) = reject_legacy_target(&target) {
            if trigger_kind == "schedule" {
                sqlx::query("UPDATE cron_jobs SET state='error', next_run_at=NULL, last_error=?, updated_at=?, claim_token=NULL WHERE id=?")
                    .bind(error.to_string()).bind(now.to_rfc3339()).bind(job_id).execute(&mut *tx).await?;
                tx.commit().await?;
            }
            return Err(error);
        }
        if expected.is_some_and(|expected| expected != &target) {
            return Err(AppError::Validation(
                "cron target changed during admission; retry".into(),
            ));
        }
        let reentrant = row.get::<i64, _>("reentrant") != 0;
        let state: String = row.get("state");
        if !reentrant {
            let has_open_run: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM cron_job_runs WHERE job_id=? AND completed_at IS NULL)",
            )
            .bind(job_id)
            .fetch_one(&mut *tx)
            .await?;
            if has_open_run {
                return Err(AppError::Validation(
                    "cron job already has an unfinished run".to_owned(),
                ));
            }
            if state == "running" && trigger_kind != "schedule" {
                return Err(AppError::Validation(
                    "cron job is already running or claimed by the scheduler".to_owned(),
                ));
            }
        }
        let run_id = Uuid::new_v4().to_string();
        sqlx::query(
            r#"
            INSERT INTO cron_job_runs (id, job_id, status, trigger_kind, summary, error, session_id, work_id, started_at, completed_at, created_at, target_snapshot)
            VALUES (?1, ?2, 'running', ?3, NULL, NULL, NULL, NULL, ?4, NULL, ?5, ?6)
            "#,
        )
        .bind(&run_id)
        .bind(job_id)
        .bind(trigger_kind)
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .bind(&target_payload)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE cron_jobs SET state='running', last_run_at=?, updated_at=?, claim_token=CASE WHEN ? IS NULL THEN claim_token ELSE NULL END WHERE id=?")
            .bind(now.to_rfc3339())
            .bind(now.to_rfc3339())
            .bind(claim_token)
            .bind(job_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(run_id)
    }

    pub(crate) async fn release_claim(&self, job_id: &str, token: &str) -> Result<()> {
        sqlx::query("UPDATE cron_jobs SET state=CASE WHEN enabled=1 THEN 'active' ELSE 'paused' END, claim_token=NULL WHERE id=? AND claim_token=?")
            .bind(job_id).bind(token).execute(self.pool.as_ref()).await?;
        Ok(())
    }

    pub(crate) async fn pending_workflow_runs(&self) -> Result<Vec<PendingWorkflowRun>> {
        let rows = sqlx::query(
            "SELECT r.job_id, r.id AS run_id, r.work_id, j.work_id AS template_workflow_id, COALESCE(r.target_snapshot, j.target_payload) AS target_payload \
             FROM cron_job_runs r JOIN cron_jobs j ON j.id=r.job_id \
             WHERE COALESCE(json_extract(r.target_snapshot, '$.kind'), j.target_kind)='workflow_run' AND r.completed_at IS NULL ORDER BY r.started_at",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| match map_pending_workflow_run(row) {
                Ok(pending) => Some(pending),
                Err(error) => {
                    let run_id: Option<String> = row.try_get("run_id").ok();
                    tracing::warn!(run_id = ?run_id, %error, "skipping unreadable Workflow run receipt");
                    None
                }
            })
            .collect())
    }

    pub(crate) async fn pending_task_runs(&self) -> Result<Vec<PendingTaskRun>> {
        let rows = sqlx::query("SELECT job_id, id AS run_id, target_snapshot, task_id, error FROM cron_job_runs WHERE completed_at IS NULL AND json_extract(target_snapshot, '$.kind')='task' ORDER BY started_at")
            .fetch_all(self.pool.as_ref()).await?;
        rows.iter()
            .map(|row| {
                Ok(PendingTaskRun {
                    job_id: row.try_get("job_id")?,
                    run_id: row.try_get("run_id")?,
                    target: serde_json::from_str(&row.try_get::<String, _>("target_snapshot")?)
                        .map_err(json_err)?,
                    task_id: row.try_get("task_id")?,
                    error: row.try_get("error")?,
                })
            })
            .collect()
    }

    pub(crate) async fn record_workflow_dispatch(
        &self,
        job_id: &str,
        run_id: &str,
        workflow_id: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let job = self.get_job(job_id).await?;
        let timezone = job.timezone.as_deref().unwrap_or("UTC");
        let next_run_at = if job.enabled && job.reentrant {
            compute_next_run_at(&job.schedule, timezone, now)?
        } else {
            None
        };
        let state = if !job.reentrant {
            CronJobState::Running
        } else if job.enabled {
            CronJobState::Active
        } else {
            CronJobState::Paused
        };
        let mut tx = self.pool.begin().await?;
        let run_update = sqlx::query(
            "UPDATE cron_job_runs SET status='running', summary='scheduled Work started', error=NULL, work_id=? WHERE id=? AND job_id=? AND completed_at IS NULL",
        )
        .bind(workflow_id)
        .bind(run_id)
        .bind(job_id)
        .execute(&mut *tx)
        .await?;
        if run_update.rows_affected() != 1 {
            return Err(AppError::NotFound(format!("cron run {run_id} not found")));
        }
        sqlx::query(
            "UPDATE cron_jobs SET state=?, last_run_at=?, next_run_at=?, last_error=NULL, updated_at=? WHERE id=? AND claim_token IS NULL",
        )
        .bind(state.as_str())
        .bind(now.to_rfc3339())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(now.to_rfc3339())
        .bind(job_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn complete_workflow_run(
        &self,
        p: CompleteWorkflowRunParams<'_>,
    ) -> Result<CronJobRecord> {
        let job = self.get_job(p.job_id).await?;
        let timezone = job.timezone.as_deref().unwrap_or("UTC");
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let run_update = sqlx::query(
            "UPDATE cron_job_runs SET status=?, summary=?, error=?, work_id=?, completed_at=? WHERE id=? AND job_id=? AND completed_at IS NULL",
        )
        .bind(p.status.as_str())
        .bind(p.summary)
        .bind(p.error)
        .bind(p.workflow_id)
        .bind(p.now.to_rfc3339())
        .bind(p.run_id)
        .bind(p.job_id)
        .execute(&mut *tx)
        .await?;
        if run_update.rows_affected() != 1 {
            return Err(AppError::NotFound(format!(
                "unfinished cron run {} not found",
                p.run_id
            )));
        }
        let other_open_runs: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM cron_job_runs WHERE job_id=? AND completed_at IS NULL)",
        )
        .bind(p.job_id)
        .fetch_one(&mut *tx)
        .await?;
        let next_run_at = if job.reentrant {
            job.next_run_at.as_deref().map(parse_rfc3339).transpose()?
        } else if other_open_runs {
            None
        } else if job.enabled {
            compute_next_run_at(&job.schedule, timezone, p.now)?
        } else {
            None
        };
        let state = if other_open_runs && !job.reentrant {
            CronJobState::Running
        } else if p.status == CronRunStatus::Error || p.status == CronRunStatus::Blocked {
            CronJobState::Error
        } else if job.enabled {
            CronJobState::Active
        } else {
            CronJobState::Paused
        };
        sqlx::query(
            "UPDATE cron_jobs SET state=?, last_run_at=?, next_run_at=?, last_error=?, updated_at=? WHERE id=? AND claim_token IS NULL",
        )
        .bind(state.as_str())
        .bind(p.now.to_rfc3339())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(p.error)
        .bind(p.now.to_rfc3339())
        .bind(p.job_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.get_job(p.job_id).await
    }

    pub(crate) async fn record_task_dispatch(
        &self,
        job_id: &str,
        run_id: &str,
        task_id: &str,
        start_error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let job = self.get_job(job_id).await?;
        let timezone = job.timezone.as_deref().unwrap_or("UTC");
        let already_dispatched: bool = sqlx::query_scalar(
            "SELECT task_id IS NOT NULL FROM cron_job_runs WHERE id=? AND job_id=?",
        )
        .bind(run_id)
        .bind(job_id)
        .fetch_one(self.pool.as_ref())
        .await?;
        let next_run_at = if job.enabled && job.reentrant && already_dispatched {
            job.next_run_at.as_deref().map(parse_rfc3339).transpose()?
        } else if job.enabled && job.reentrant {
            compute_next_run_at(&job.schedule, timezone, now)?
        } else {
            None
        };
        let state = if !job.reentrant {
            CronJobState::Running
        } else if job.enabled {
            CronJobState::Active
        } else {
            CronJobState::Paused
        };
        let mut tx = self.pool.begin().await?;
        let run_update = sqlx::query(
            "UPDATE cron_job_runs SET status='running', summary='scheduled Task created', error=?, task_id=? WHERE id=? AND job_id=? AND completed_at IS NULL",
        )
        .bind(start_error)
        .bind(task_id)
        .bind(run_id)
        .bind(job_id)
        .execute(&mut *tx)
        .await?;
        if run_update.rows_affected() != 1 {
            return Err(AppError::NotFound(format!("cron run {run_id} not found")));
        }
        sqlx::query(
            "UPDATE cron_jobs SET state=?, last_run_at=?, next_run_at=?, last_error=?, updated_at=? WHERE id=? AND claim_token IS NULL",
        )
        .bind(state.as_str())
        .bind(now.to_rfc3339())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(start_error)
        .bind(now.to_rfc3339())
        .bind(job_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn complete_task_run(
        &self,
        p: CompleteTaskRunParams<'_>,
    ) -> Result<CronJobRecord> {
        let job = self.get_job(p.job_id).await?;
        let timezone = job.timezone.as_deref().unwrap_or("UTC");
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let run_update = sqlx::query(
            "UPDATE cron_job_runs SET status=?, summary=?, error=?, task_id=?, completed_at=? WHERE id=? AND job_id=? AND completed_at IS NULL",
        )
        .bind(p.status.as_str())
        .bind(p.summary)
        .bind(p.error)
        .bind(p.task_id)
        .bind(p.now.to_rfc3339())
        .bind(p.run_id)
        .bind(p.job_id)
        .execute(&mut *tx)
        .await?;
        if run_update.rows_affected() != 1 {
            return Err(AppError::NotFound(format!(
                "unfinished cron run {} not found",
                p.run_id
            )));
        }
        let other_open_runs: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM cron_job_runs WHERE job_id=? AND completed_at IS NULL)",
        )
        .bind(p.job_id)
        .fetch_one(&mut *tx)
        .await?;
        let next_run_at = if job.reentrant {
            job.next_run_at.as_deref().map(parse_rfc3339).transpose()?
        } else if other_open_runs {
            None
        } else if job.enabled {
            compute_next_run_at(&job.schedule, timezone, p.now)?
        } else {
            None
        };
        let state = if other_open_runs && !job.reentrant {
            CronJobState::Running
        } else if p.status == CronRunStatus::Error || p.status == CronRunStatus::Blocked {
            CronJobState::Error
        } else if job.enabled {
            CronJobState::Active
        } else {
            CronJobState::Paused
        };
        sqlx::query(
            "UPDATE cron_jobs SET state=?, last_run_at=?, next_run_at=?, last_error=?, updated_at=? WHERE id=? AND claim_token IS NULL",
        )
        .bind(state.as_str())
        .bind(p.now.to_rfc3339())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(p.error)
        .bind(p.now.to_rfc3339())
        .bind(p.job_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.get_job(p.job_id).await
    }

    pub async fn complete_run(&self, p: CompleteRunParams<'_>) -> Result<CronJobRecord> {
        let job = self.get_job(p.job_id).await?;
        let timezone = job.timezone.as_deref().unwrap_or("UTC");
        let next_run_at = if job.enabled {
            compute_next_run_at(&job.schedule, timezone, p.now)?
        } else {
            None
        };
        let job_state = match p.status {
            CronRunStatus::Running => CronJobState::Running,
            CronRunStatus::Ok => {
                if job.enabled {
                    CronJobState::Active
                } else {
                    CronJobState::Paused
                }
            }
            CronRunStatus::Error | CronRunStatus::Blocked => CronJobState::Error,
        };

        let mut tx = self.pool.begin().await?;
        sqlx::query(
            r#"
            UPDATE cron_job_runs
            SET status = ?1, summary = ?2, error = ?3, session_id = ?4, work_id = ?5, completed_at = ?6
            WHERE id = ?7
            "#,
        )
        .bind(p.status.as_str())
        .bind(p.summary)
        .bind(p.error)
        .bind(p.session_id)
        .bind(p.workflow_id)
        .bind(p.now.to_rfc3339())
        .bind(p.run_id)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            UPDATE cron_jobs
            SET state = ?1, last_run_at = ?2, next_run_at = ?3, last_error = ?4, updated_at = ?5
            WHERE id = ?6 AND claim_token IS NULL
            "#,
        )
        .bind(job_state.as_str())
        .bind(p.now.to_rfc3339())
        .bind(next_run_at.as_ref().map(DateTime::<Utc>::to_rfc3339))
        .bind(p.error)
        .bind(p.now.to_rfc3339())
        .bind(p.job_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        self.get_job(p.job_id).await
    }

    pub async fn list_runs(&self, job_id: &str, limit: i64) -> Result<Vec<CronRunRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT id, job_id, status, trigger_kind, summary, error, session_id, work_id, task_id, json_extract(target_snapshot, '$.project_id') AS project_id, json_extract(target_snapshot, '$.kind') AS snapshot_kind, started_at, completed_at, created_at
            FROM cron_job_runs
            WHERE job_id = ?1
            ORDER BY started_at DESC
            LIMIT ?2
            "#,
        )
        .bind(job_id)
        .bind(limit)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter().map(map_cron_run).collect()
    }
}

fn schedule_kind(schedule: &CronScheduleInput) -> &'static str {
    match schedule {
        CronScheduleInput::Every { .. } => "every",
        CronScheduleInput::At { .. } => "at",
        CronScheduleInput::Cron { .. } => "cron",
    }
}

fn target_kind(target: &CronTargetInput) -> &'static str {
    match target {
        CronTargetInput::AgentTurn { .. } => "agent_turn",
        CronTargetInput::WorkflowRun { .. } => "workflow_run",
        CronTargetInput::Task { .. } => "task",
    }
}

fn target_workflow_id(target: &CronTargetInput) -> Option<&str> {
    match target {
        CronTargetInput::WorkflowRun { workflow_id, .. } => Some(workflow_id),
        CronTargetInput::AgentTurn { .. } | CronTargetInput::Task { .. } => None,
    }
}

fn reject_legacy_target(target: &CronTargetInput) -> Result<()> {
    if matches!(target, CronTargetInput::WorkflowRun { .. }) {
        return Err(AppError::Validation(
            "Workflow schedules must be reconfigured as Task schedules".into(),
        ));
    }
    Ok(())
}

fn validate_job_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(AppError::Validation("cron job name is required".to_owned()));
    }
    Ok(())
}

fn validate_schedule(schedule: &CronScheduleInput) -> Result<()> {
    match schedule {
        CronScheduleInput::Every { interval_seconds } => {
            if *interval_seconds <= 0 {
                return Err(AppError::Validation(
                    "every schedule requires interval_seconds > 0".to_owned(),
                ));
            }
            Ok(())
        }
        CronScheduleInput::At { run_at } => {
            parse_rfc3339(run_at)?;
            Ok(())
        }
        CronScheduleInput::Cron { expr } => {
            CronExpr::parse(expr)?;
            Ok(())
        }
    }
}

fn validate_target(target: &CronTargetInput) -> Result<()> {
    match target {
        CronTargetInput::AgentTurn { message, .. } => {
            if message.trim().is_empty() {
                return Err(AppError::Validation(
                    "agent turn target requires a message".to_owned(),
                ));
            }
        }
        CronTargetInput::Task {
            project_id,
            title,
            request,
            criteria,
            workflow_id,
        } => {
            if [project_id, title, request, workflow_id]
                .iter()
                .any(|s| s.trim().is_empty())
                || criteria.is_empty()
                || criteria.iter().any(|s| s.trim().is_empty())
            {
                return Err(AppError::Validation(
                    "Task target requires project_id, title, request, criteria and workflow_id"
                        .into(),
                ));
            }
        }
        CronTargetInput::WorkflowRun { workflow_id, .. } => {
            if workflow_id.trim().is_empty() {
                return Err(AppError::Validation(
                    "workflow_run target requires workflow_id".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

fn parse_timezone(tz: &str) -> Result<Tz> {
    tz.parse::<Tz>()
        .map_err(|_| AppError::Validation(format!("invalid timezone: {tz}")))
}

/// The system's IANA time zone, else a fixed `Etc/GMT` zone for the current UTC offset.
fn detect_system_timezone() -> String {
    if let Some((name, _)) = crate::runtime_context::system_time_zone() {
        return name;
    }
    let hours = Local::now().offset().local_minus_utc() / 3600;
    if hours == 0 {
        "UTC".to_owned()
    } else {
        // Etc/GMT sign convention is inverted: UTC+9 = Etc/GMT-9
        format!("Etc/GMT{:+}", -hours)
    }
}

fn compute_next_run_at(
    schedule: &CronScheduleInput,
    timezone: &str,
    now: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>> {
    let tz = parse_timezone(timezone)?;
    match schedule {
        CronScheduleInput::Every { interval_seconds } => {
            Ok(Some(now + Duration::seconds(*interval_seconds)))
        }
        CronScheduleInput::At { run_at } => {
            let at = parse_rfc3339(run_at)?;
            Ok((at > now).then_some(at))
        }
        CronScheduleInput::Cron { expr } => CronExpr::parse(expr)?.next_after(now, tz).map(Some),
    }
}

fn map_cron_job(row: sqlx::sqlite::SqliteRow) -> Result<CronJobRecord> {
    let schedule_payload = row.get::<String, _>("schedule_payload");
    let target_payload = row.get::<String, _>("target_payload");
    Ok(CronJobRecord {
        id: row.get("id"),
        name: row.get("name"),
        description: row.get("description"),
        schedule: serde_json::from_str(&schedule_payload).map_err(json_err)?,
        timezone: row.get("timezone"),
        target: serde_json::from_str(&target_payload).map_err(json_err)?,
        enabled: row.get::<i64, _>("enabled") != 0,
        reentrant: row.get::<i64, _>("reentrant") != 0,
        state: parse_state(&row.get::<String, _>("state"))?,
        last_run_at: row.get("last_run_at"),
        next_run_at: row.get("next_run_at"),
        last_error: row.get("last_error"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        claim_token: row.get("claim_token"),
        health: crate::safety::health_of(&row),
    })
}

fn map_pending_workflow_run(row: &sqlx::sqlite::SqliteRow) -> Result<PendingWorkflowRun> {
    let target: CronTargetInput =
        serde_json::from_str(&row.try_get::<String, _>("target_payload")?).map_err(json_err)?;
    let CronTargetInput::WorkflowRun {
        input,
        workflow_id: template_workflow_id,
    } = target
    else {
        return Err(AppError::Validation(
            "cron target kind does not match its payload".to_owned(),
        ));
    };
    Ok(PendingWorkflowRun {
        job_id: row.try_get("job_id")?,
        run_id: row.try_get("run_id")?,
        template_workflow_id,
        workflow_id: row.try_get("work_id")?,
        input,
    })
}

fn map_cron_run(row: sqlx::sqlite::SqliteRow) -> Result<CronRunRecord> {
    Ok(CronRunRecord {
        id: row.get("id"),
        job_id: row.get("job_id"),
        status: parse_run_status(&row.get::<String, _>("status"))?,
        trigger_kind: row.get("trigger_kind"),
        summary: row.get("summary"),
        error: row.get("error"),
        session_id: row.get("session_id"),
        workflow_id: row.get("work_id"),
        task_id: row.get("task_id"),
        project_id: row.get("project_id"),
        visibility_project: match row.get::<Option<String>, _>("snapshot_kind").as_deref() {
            Some("task") => row.get::<Option<String>, _>("project_id").map(Some),
            Some("agent_turn" | "workflow_run") => Some(None),
            _ => None,
        },
        started_at: row.get("started_at"),
        completed_at: row.get("completed_at"),
        created_at: row.get("created_at"),
    })
}

fn parse_state(value: &str) -> Result<CronJobState> {
    match value {
        "active" => Ok(CronJobState::Active),
        "paused" => Ok(CronJobState::Paused),
        "running" => Ok(CronJobState::Running),
        "error" => Ok(CronJobState::Error),
        _ => Err(AppError::Validation(format!("invalid cron state: {value}"))),
    }
}

fn parse_run_status(value: &str) -> Result<CronRunStatus> {
    match value {
        "running" => Ok(CronRunStatus::Running),
        "ok" => Ok(CronRunStatus::Ok),
        "error" => Ok(CronRunStatus::Error),
        "blocked" => Ok(CronRunStatus::Blocked),
        _ => Err(AppError::Validation(format!(
            "invalid cron run status: {value}"
        ))),
    }
}

fn json_err(error: serde_json::Error) -> AppError {
    AppError::Validation(format!("invalid json payload: {error}"))
}

#[cfg(test)]
#[path = "cron_manager_tests.rs"]
mod tests;
