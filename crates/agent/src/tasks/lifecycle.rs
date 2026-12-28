use super::*;

const LEASE_SECONDS: i64 = 120;
const MAX_SCHEDULED_WAITS: i64 = 3;

/// Hold the writer lock while checking the lease and applying its transition.
pub(super) async fn leased(db: &mut SqliteConnection, lease: &TaskLease) -> Result<Task> {
    let task = owned(db, lease).await?;
    // The admitting chat and delegated work have independent lifetimes.
    let stopped: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id=?
         AND (abort_requested=1 OR state IN ('aborted','failed','completed')))",
    )
    .bind(&task.run_id)
    .fetch_one(&mut *db)
    .await?;
    if stopped {
        return Err(AppError::Conflict("Task run stopped".into()));
    }
    access::check_member(db, &task.origin, &task.assignee_bot_id).await?;
    Ok(task)
}

// Cleanup must still be able to relinquish an aborted run's current lease.
async fn owned(db: &mut SqliteConnection, lease: &TaskLease) -> Result<Task> {
    sqlx::query_as(
        "SELECT * FROM task_state WHERE task_id=? AND revision=? AND run_id=?
        AND lease_token=? AND status='in_progress' AND lease_expires_at>unixepoch()",
    )
    .bind(&lease.task.task_id)
    .bind(lease.task.revision)
    .bind(&lease.task.run_id)
    .bind(&lease.lease_token)
    .fetch_optional(db)
    .await?
    .ok_or_else(stale)
}

// For tracked turns, commit completion with the result and outbox. A racing
// HTTP abort either wins before this transaction or sees the terminal run.
// The engine's mark_completed still retires the token and wakes listeners.
pub(super) async fn complete_run(db: &mut SqliteConnection, task: &Task, text: &str) -> Result<()> {
    use crate::runtime::{
        store::{FieldUpdate, RunPatch, RunStore},
        RunState,
    };
    let run = task.run_id.as_deref().ok_or_else(stale)?;
    let tracked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id=?)")
        .bind(run)
        .fetch_one(&mut *db)
        .await?;
    if tracked {
        let snapshot = RunStore::patch_run_on(
            db,
            run,
            RunPatch {
                state: Some(RunState::Completed),
                output_text: FieldUpdate::Set(text.to_owned()),
                active_tool: FieldUpdate::Clear,
                set_completed_at: true,
                event_type: Some("completed".into()),
                event_message: Some("Run completed successfully.".into()),
                ..RunPatch::default()
            },
        )
        .await?;
        if snapshot.state != RunState::Completed {
            return Err(stale());
        }
    }
    Ok(())
}

enum Outcome<'a> {
    Complete(&'a str, Option<&'a SharedEvidence>),
    Pause(&'a str),
    Question(&'a str),
    Until(i64),
    Inputs(&'a [String]),
}

impl TaskStore {
    pub async fn claim(&self, task_id: &str, revision: i64) -> Result<Option<TaskLease>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let lease_token = id();
        let claimed=sqlx::query("UPDATE tasks SET status='in_progress',run_id=?,lease_token=?,lease_expires_at=unixepoch()+?
            WHERE task_id=? AND revision=? AND task_id IN (SELECT task_id FROM runnable_tasks WHERE task_id=tasks.task_id)")
            .bind(id()).bind(&lease_token).bind(LEASE_SECONDS).bind(task_id).bind(revision).execute(&mut *tx).await?;
        let lease = if claimed.rows_affected() == 1 {
            Some(TaskLease {
                task: fetch(&mut tx, task_id).await?,
                lease_token,
            })
        } else {
            None
        };
        tx.commit().await?;
        Ok(lease)
    }

    pub async fn renew(&self, lease: &TaskLease) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        match leased(&mut tx, lease).await {
            Ok(_) => {}
            Err(AppError::Conflict(_) | AppError::Refused { .. }) => return Ok(false),
            Err(error) => return Err(error),
        }
        let renewed = sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch()+? WHERE task_id=? AND revision=?
            AND run_id=? AND lease_token=? AND status='in_progress' AND lease_expires_at>unixepoch()")
            .bind(LEASE_SECONDS).bind(&lease.task.task_id).bind(lease.task.revision)
            .bind(&lease.task.run_id).bind(&lease.lease_token).execute(&mut *tx).await?.rows_affected()==1;
        tx.commit().await?;
        Ok(renewed)
    }

    pub async fn complete(&self, lease: &TaskLease, result: &str) -> Result<Task> {
        self.complete_with_evidence(lease, result, None).await
    }
    pub(crate) async fn complete_with_evidence(
        &self,
        lease: &TaskLease,
        result: &str,
        evidence: Option<&SharedEvidence>,
    ) -> Result<Task> {
        required(result)?;
        self.finish(lease, Outcome::Complete(result, evidence))
            .await
    }
    pub async fn pause(&self, lease: &TaskLease, reason: &str) -> Result<Task> {
        required(reason)?;
        self.finish(lease, Outcome::Pause(reason)).await
    }
    pub async fn wait_for_answer(&self, lease: &TaskLease, question: &str) -> Result<Task> {
        required(question)?;
        self.finish(lease, Outcome::Question(question)).await
    }
    pub async fn wait_until(&self, lease: &TaskLease, when: i64) -> Result<Task> {
        self.finish(lease, Outcome::Until(when)).await
    }
    pub async fn wait_for(&self, lease: &TaskLease, inputs: &[String]) -> Result<Task> {
        self.finish(lease, Outcome::Inputs(inputs)).await
    }

    async fn finish(&self, lease: &TaskLease, outcome: Outcome<'_>) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task = if matches!(outcome, Outcome::Pause(_)) {
            owned(&mut tx, lease).await?
        } else {
            leased(&mut tx, lease).await?
        };
        let mut result = None;
        let mut question = None;
        let mut wake = None;
        let waiting = matches!(outcome, Outcome::Inputs(_));
        let reason = match outcome {
            Outcome::Complete(value, evidence) => {
                artifacts::validate_completion(&mut tx, &task).await?;
                complete_run(&mut tx, &task, value).await?;
                review::submit(&mut tx, &task, value, evidence).await?;
                result = Some(value);
                None
            }
            Outcome::Question(value) => {
                question = Some(id());
                Some(value)
            }
            Outcome::Pause(reason) => Some(reason),
            Outcome::Until(when) => {
                let scheduled = sqlx::query(
                    "UPDATE tasks SET scheduled_waits=scheduled_waits+1
                     WHERE task_id=? AND ?>unixepoch() AND scheduled_waits<?",
                )
                .bind(&task.task_id)
                .bind(when)
                .bind(MAX_SCHEDULED_WAITS)
                .execute(&mut *tx)
                .await?;
                if scheduled.rows_affected() == 0 {
                    return Err(AppError::Validation(format!(
                        "Choose a future time. Each task revision permits {MAX_SCHEDULED_WAITS} scheduled waits."
                    )));
                }
                wake = Some(when);
                Some("Waiting until scheduled time")
            }
            Outcome::Inputs(inputs) => {
                if inputs.is_empty() || inputs.len() > 32 {
                    return Err(AppError::Validation(
                        "Choose 1 to 32 required task IDs".into(),
                    ));
                }
                let mut added = false;
                for id in inputs {
                    added |= dependencies::link(&mut tx, &task, id, true).await?;
                }
                if !added {
                    return Err(AppError::Conflict("No new required inputs".into()));
                }
                Some("Waiting for required tasks")
            }
        };
        let result = result.filter(|_| task.review_mode == ReviewMode::Auto);
        let changed=sqlx::query("UPDATE tasks SET status=?,result=?,waiting_reason=?,question_id=?,wake_at=?,waiting_inputs=?,
            lease_token=NULL,lease_expires_at=NULL,run_id=NULL WHERE task_id=? AND lease_expires_at>unixepoch()")
            .bind(if result.is_some(){"done"}else{"waiting"}).bind(result).bind(reason).bind(&question).bind(wake).bind(waiting)
            .bind(&task.task_id).execute(&mut *tx).await?;
        if changed.rows_affected() != 1 {
            return Err(stale());
        }
        match outcome {
            Outcome::Inputs(_) => dependencies::refresh(&mut tx, Some(&task.task_id), None).await?,
            Outcome::Complete(value, _) if result.is_some() => {
                dependencies::refresh(&mut tx, None, Some(&task.task_id)).await?;
                if task.parent_task_id.is_none() {
                    delivery::enqueue(&mut tx, &task, None, value).await?;
                }
            }
            Outcome::Question(_)
                if task.parent_task_id.is_some()
                    && sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM task_team WHERE task_id=?)",
                    )
                    .bind(&task.task_id)
                    .fetch_one(&mut *tx)
                    .await? => {}
            Outcome::Question(value) => {
                delivery::enqueue(&mut tx, &task, question.as_deref(), value).await?;
            }
            _ => {}
        }
        let updated = fetch(&mut tx, &task.task_id).await?;
        tx.commit().await?;
        Ok(updated)
    }

    /// The incoming message has its own ID. Every other routing field must
    /// match the question, including the operator and the speaking account.
    pub async fn answer(
        &self,
        origin: &TaskOrigin,
        question_id: &str,
        answer: &str,
    ) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task = Self::answer_in(&mut tx, origin, question_id, answer).await?;
        tx.commit().await?;
        Ok(task)
    }

    /// Caller holds a write transaction containing its ingress receipt.
    pub async fn answer_in(
        tx: &mut SqliteConnection,
        origin: &TaskOrigin,
        question_id: &str,
        answer: &str,
    ) -> Result<Task> {
        required(answer)?;
        let key = origin.source_key()?;
        let mut task: Task =
            sqlx::query_as("SELECT * FROM task_state WHERE task_id=(SELECT task_id FROM operator_task_questions WHERE question_id=?)")
                .bind(question_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(stale)?;
        access::check_member(tx, &task.origin, &task.assignee_bot_id).await?;
        task.origin
            .source_message_id
            .clone_from(&origin.source_message_id);
        if &task.origin != origin {
            return Err(stale());
        }
        let inserted = sqlx::query(
            "INSERT INTO task_answers(source_key,question_id,task_id,answer,question,task_revision)
             VALUES(?,?,?,?,?,?) ON CONFLICT DO NOTHING",
        )
        .bind(key)
        .bind(question_id)
        .bind(&task.task_id)
        .bind(answer)
        .bind(&task.waiting_reason)
        .bind(task.revision)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() != 1 {
            return Err(stale());
        }
        sqlx::query("UPDATE tasks SET answer=?,status='todo',question_id=NULL,pause_question=0,waiting_reason=NULL WHERE task_id=?")
            .bind(answer).bind(&task.task_id).execute(&mut *tx).await?;
        fetch(tx, &task.task_id).await
    }

    /// Only explicitly paused or interrupted work can be resumed manually.
    pub async fn resume(&self, task_id: &str, revision: i64) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let changed=sqlx::query("UPDATE tasks SET status='todo',waiting_reason=NULL,question_id=NULL,pause_question=0 WHERE task_id=? AND revision=?
            AND NOT EXISTS(SELECT 1 FROM task_reviews r WHERE r.task_id=tasks.task_id AND r.revision=tasks.revision)
            AND status='waiting' AND waiting_inputs=0 AND (question_id IS NULL OR pause_question=1) AND wake_at IS NULL")
            .bind(task_id).bind(revision).execute(&mut *tx).await?;
        if changed.rows_affected() != 1 {
            return Err(stale());
        }
        let updated = fetch(&mut tx, task_id).await?;
        access::check_member(&mut tx, &updated.origin, &updated.assignee_bot_id).await?;
        tx.commit().await?;
        Ok(updated)
    }

    pub async fn next_wake(&self) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar("SELECT MIN(t) FROM (SELECT MIN(wake_at) t FROM tasks UNION ALL SELECT MIN(lease_expires_at) FROM tasks UNION ALL SELECT MIN(claimed_until) FROM task_reviews)")
            .fetch_one(self.pool.as_ref()).await?)
    }

    /// Boot only, before dispatching any sends. Keep unexpired leases intact.
    pub async fn recover(&self) -> Result<()> {
        crate::team_ops::BotAdmin::recover_proposals(self.pool.as_ref()).await?;
        sqlx::query("UPDATE task_deliveries SET status='unknown' WHERE status='sending'")
            .execute(self.pool.as_ref())
            .await?;
        self.expire().await
    }

    /// The database rechecks the deadline under the writer lock. A stale
    /// timer cannot take over a renewed run or replay uncertain effects.
    /// The coordinator rechecks any create-only receipt on restart and
    /// commits its outbox atomically with completion.
    pub async fn expire(&self) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        review::expire(&mut tx).await?;
        // An abort may commit just before the process exits. Respect it
        // even if the cleanup path had no time to release the lease.
        sqlx::query(
            "UPDATE tasks SET status='waiting',run_id=NULL,lease_token=NULL,lease_expires_at=NULL,
            waiting_inputs=0,waiting_reason='Task stopped. Review prior actions before resuming.'
            WHERE status='in_progress' AND lease_expires_at<=unixepoch() AND EXISTS(
                SELECT 1 FROM runtime_runs r WHERE r.id=tasks.run_id
                AND (r.abort_requested=1 OR r.state='aborted'))",
        )
        .execute(&mut *tx)
        .await?;
        // A crash before report_team must not automatically replay a device write.
        sqlx::query(
            "UPDATE tasks SET status='waiting',run_id=NULL,lease_token=NULL,lease_expires_at=NULL,
             waiting_inputs=0,waiting_reason=?
             WHERE status='in_progress' AND lease_expires_at<=unixepoch() AND coordinator_run_id IS NOT NULL
               AND EXISTS(SELECT 1 FROM space_local_jobs WHERE task_run_id=tasks.run_id
                          AND kind='create' AND state IN ('waiting_for_device','running'))",
        )
        .bind(delivery_file::UNCONFIRMED)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE tasks SET status='waiting',run_id=NULL,lease_token=NULL,lease_expires_at=NULL,
            waiting_inputs=(coordinator_run_id IS NOT NULL),
            waiting_reason=CASE WHEN coordinator_run_id IS NOT NULL THEN 'Waiting for delegated tasks'
                ELSE 'Run interrupted. Check prior actions before resuming.' END
            WHERE status='in_progress' AND lease_expires_at<=unixepoch()",
        )
        .execute(&mut *tx)
        .await?;
        dependencies::refresh(&mut tx, None, None).await?;
        sqlx::query(
            "UPDATE tasks SET status='todo',wake_at=NULL,waiting_reason=NULL
            WHERE status='waiting' AND wake_at<=unixepoch()",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
