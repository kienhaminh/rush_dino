//! Related assignments share the operator-facing bot’s request. The
//! coordinator may create only its reserved output before publication.
use super::{lifecycle::leased, *};

#[path = "agreement.rs"]
mod agreement;

impl TaskStore {
    pub(crate) async fn handoff(&self, task: &Task) -> Result<Option<TaskHandoff>> {
        if task.coordinator_run_id.is_none() {
            return Ok(None);
        }
        Ok(sqlx::query_as(
            "SELECT operator_message,draft,agreement,delivery_path,repair_draft,
               EXISTS(SELECT 1 FROM task_auto_delivery a JOIN space_local_grants g ON a.grant_hash=g.token_hash
                   WHERE a.task_id=h.task_id AND a.revision=h.revision AND g.space_id=?) AS auto_delivery
             FROM task_handoffs h WHERE task_id=? AND revision=?",
        )
        .bind(crate::safety::link_check::PERSONAL_SPACE_ID)
        .bind(&task.task_id)
        .bind(task.revision)
        .fetch_optional(self.pool.as_ref())
        .await?)
    }

    /// The Board owns the final reply once an immediate assignment commits.
    pub async fn has_task_reply(&self, run: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE coordinator_run_id=?1 OR admission_run_id=?1)",
        )
        .bind(run)
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    pub(crate) async fn delegate<'a>(
        &self,
        input: NewTask,
        source_run: Option<&str>,
        request: Option<&str>,
        brief: Option<&str>,
        files: media::Files<'_>,
        spec: impl Into<TaskSpec<'a>>,
    ) -> Result<Task> {
        let spec = spec.into();
        let delivery_path = spec
            .delivery
            .filter(|value| !matches!(*value, "chat" | "auto"));
        let run = source_run.ok_or_else(access::denied)?;
        let o = &input.origin;
        let source = o.source_key()?;
        let key = serde_json::json!(["coordinator", source, o.reply_bot_id]).to_string();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM user_notifications WHERE id=?)",
        )
        .bind(crate::bot_messages::final_notification_id(run))
        .fetch_one(&mut *tx)
        .await?
        {
            return Err(AppError::Conflict(
                "A final answer has already been sent.".into(),
            ));
        }
        if input.assignee_bot_id == o.reply_bot_id
            && delivery_path.is_none()
            && spec.delivery != Some("auto")
        {
            // Concurrent creates serialize under the writer lock. A retry of
            // the first key is still a single assignment, in either mode.
            let needs_join: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM tasks WHERE source_key=?1 AND
                    (parent_task_id IS NOT NULL OR (admission_run_id=?2 AND objective_key<>?3)))",
            )
            .bind(&source)
            .bind(run)
            .bind(&input.objective_key)
            .fetch_one(&mut *tx)
            .await?;
            if !needs_join {
                let task = insert(&mut tx, &input, None, files, spec).await?;
                let admitted = sqlx::query(
                    "UPDATE tasks SET admission_run_id=?1 WHERE task_id=?2 AND (
                        admission_run_id=?1 OR (admission_run_id IS NULL AND (status='todo' OR waiting_inputs=1)
                        AND revision=1 AND EXISTS(SELECT 1 FROM runtime_runs WHERE id=?1
                        AND state NOT IN ('completed','failed','aborted') AND abort_requested=0)))",
                )
                .bind(run)
                .bind(&task.task_id)
                .execute(&mut *tx)
                .await?;
                if admitted.rows_affected() != 1 {
                    return Err(stale());
                }
                // A later peer can promote this standalone task into a team.
                // Remember an explicit chat choice without storing any chat content.
                if spec.delivery == Some("chat") {
                    sqlx::query(
                        "INSERT INTO task_handoffs(task_id,revision) VALUES(?,?)
                                 ON CONFLICT(task_id) DO NOTHING",
                    )
                    .bind(&task.task_id)
                    .bind(task.revision)
                    .execute(&mut *tx)
                    .await?;
                }
                tx.commit().await?;
                return Ok(task);
            }
        }
        // The triggering message can be just "yes". The source bot still has
        // the negotiated scope here. Freeze it once, before any child can run.
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT goal FROM tasks WHERE source_key=? AND objective_key='coordinate'",
        )
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
        let goal = existing.as_deref().or_else(|| brief.map(str::trim).filter(|s| !s.is_empty()))
            .ok_or_else(|| AppError::Validation(
                "Provide brief with the whole approved project, deliverables and constraints. Keep text specific to this assignment.".into(),
            ))?;
        let inserted = sqlx::query("INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,
            execution_conversation_id,goal,space_id,coordinator_run_id,status,waiting_inputs,waiting_reason,title,review_mode)
            SELECT ?1,?2,'coordinate',?3,?4,?4,?5,?6,?7,?8,'waiting',1,'Waiting for delegated tasks',?9,?10
            WHERE EXISTS (SELECT 1 FROM runtime_runs WHERE id=?8 AND state NOT IN ('completed','failed','aborted'))
            ON CONFLICT(source_key,objective_key) DO NOTHING")
            .bind(id()).bind(&key).bind(Json(o)).bind(&o.reply_bot_id).bind(id()).bind(goal)
            .bind(&input.space_id).bind(run).bind(fallback_title(goal)).bind(if spec.review_mode.is_some(){ReviewMode::User}else{ReviewMode::Auto}).execute(&mut *tx).await?;
        let parent: Task = sqlx::query_as(
            "SELECT * FROM task_state WHERE source_key=? AND objective_key='coordinate'",
        )
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(stale)?;
        if inserted.rows_affected() == 1 {
            let chat_only: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM tasks t JOIN task_handoffs h USING(task_id,revision)
                 WHERE t.source_key=? AND t.admission_run_id=?)",
            )
            .bind(&source)
            .bind(run)
            .fetch_one(&mut *tx)
            .await?;
            if chat_only && spec.delivery.is_some_and(|value| value != "chat") {
                return Err(AppError::Conflict(
                    "The first assignment already selected chat.".into(),
                ));
            }
            let (operator_message, prior) = agreement::capture(&mut tx, o, request).await?;
            sqlx::query(
                "INSERT INTO task_handoffs(task_id,revision,operator_message,agreement,delivery_path)
                 VALUES(?,?,?,?,?)",
            )
            .bind(&parent.task_id)
            .bind(parent.revision)
            .bind(operator_message)
            .bind(Json(prior))
            .bind(delivery_path)
            .execute(&mut *tx)
            .await?;
            if let Some(path) = delivery_path {
                if !delivery_file::eligible(&parent, files) {
                    return Err(access::denied());
                }
                delivery_file::reserve(&mut tx, &parent, path).await?;
            } else if !chat_only
                && spec.delivery != Some("chat")
                && input.due_at.is_none()
                && delivery_file::eligible(&parent, files)
            {
                sqlx::query(
                    "INSERT INTO task_auto_delivery(task_id,revision,grant_hash)
                    SELECT ?,?,token_hash FROM space_local_grants WHERE space_id=?",
                )
                .bind(&parent.task_id)
                .bind(parent.revision)
                .bind(crate::safety::link_check::PERSONAL_SPACE_ID)
                .execute(&mut *tx)
                .await?;
            }
        } else if spec.delivery.is_some() {
            let matches: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM task_handoffs
                 WHERE task_id=?1 AND revision=?2 AND delivery_path IS ?3
                   AND (?4!='chat' OR NOT EXISTS(SELECT 1 FROM task_auto_delivery WHERE task_id=?1 AND revision=?2)))",
            )
            .bind(&parent.task_id)
            .bind(parent.revision)
            .bind(delivery_path)
            .bind(spec.delivery)
            .fetch_one(&mut *tx)
            .await?;
            if !matches {
                return Err(AppError::Conflict(
                    "The first assignment already fixed the delivery destination.".into(),
                ));
            }
        }
        if parent.origin != *o || parent.space_id != input.space_id || parent.revision != 1 {
            return Err(stale());
        }
        // Replays may read an existing assignment after the turn closes.
        // New siblings must belong to the same, still-open admission turn.
        let allowed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE parent_task_id=?1 AND objective_key=?2)
            OR EXISTS(SELECT 1 FROM tasks p JOIN runtime_runs r ON r.id=p.coordinator_run_id
                WHERE p.task_id=?1 AND r.id=?3 AND p.status='waiting' AND p.waiting_inputs=1
                AND r.state NOT IN ('completed','failed','aborted') AND r.abort_requested=0)",
        )
        .bind(&parent.task_id)
        .bind(&input.objective_key)
        .bind(run)
        .fetch_one(&mut *tx)
        .await?;
        if !allowed {
            return Err(stale());
        }
        // A pending self-assignment has never been claimable, so it has
        // neither a live lease nor children or deliveries to move.
        let moved: Vec<String> = sqlx::query_scalar(
            "UPDATE tasks SET parent_task_id=?,parent_revision=1,depth=1,admission_run_id=NULL,review_mode='auto'
            WHERE source_key=? AND admission_run_id=? AND status IN ('todo','waiting') RETURNING task_id",
        )
        .bind(&parent.task_id)
        .bind(&source)
        .bind(run)
        .fetch_all(&mut *tx)
        .await?;
        for id in moved {
            dependencies::link(&mut tx, &parent, &id, true).await?;
        }
        tree::check_budget(&mut tx, &parent, &input.objective_key).await?;
        let child = insert(&mut tx, &input, Some(&parent), files, spec).await?;
        dependencies::link(&mut tx, &parent, &child.task_id, true).await?;
        tx.commit().await?;
        Ok(child)
    }

    // Both the last peer and the opening chat turn can finish first. The
    // dispatcher checks their committed states on boot and every signal.
    pub(super) async fn release_coordinators(&self) -> Result<()> {
        sqlx::query(
            "UPDATE tasks SET status='todo',waiting_inputs=0,waiting_reason=NULL
            WHERE coordinator_run_id IS NOT NULL AND status='waiting' AND waiting_inputs=1
            AND NOT EXISTS(SELECT 1 FROM runtime_runs r WHERE r.id=tasks.coordinator_run_id
                AND r.state NOT IN ('failed','aborted','completed'))
            AND task_id IN (SELECT root_id FROM task_coordinator_ready)",
        )
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    // A worker sees its own question. The coordinator sees the wording it
    // sent to the operator, only for members of the current revision.
    pub(crate) async fn decisions(&self, task: &Task) -> Result<Vec<(String, String)>> {
        // Corrections preserve the original assignment. Follow only revisions
        // joined by review feedback, never a reassignment or a new scope.
        let coordinator = task.coordinator_run_id.is_some();
        Ok(sqlx::query_as(
            "WITH RECURSIVE scope(task_id,revision) AS (
                SELECT task_id,revision FROM tasks WHERE task_id=?1 AND revision=?2 AND NOT ?3
                UNION ALL
                SELECT t.task_id,t.revision FROM task_team m JOIN tasks t ON t.task_id=m.task_id
                WHERE ?3 AND m.root_id=?1 AND EXISTS(SELECT 1 FROM tasks WHERE task_id=?1 AND revision=?2)
                UNION ALL
                SELECT r.task_id,r.revision FROM scope s JOIN task_reviews r
                ON r.task_id=s.task_id AND r.revision=s.revision-1 WHERE r.feedback IS NOT NULL)
             SELECT CASE WHEN ?3 THEN d.text ELSE a.question END, a.answer
             FROM scope s JOIN task_answers a ON a.task_id=s.task_id AND a.task_revision=s.revision
             LEFT JOIN task_deliveries d ON d.task_id=s.task_id AND d.revision=s.revision
                AND d.question_id=a.question_id
             WHERE CASE WHEN ?3 THEN d.text ELSE a.question END IS NOT NULL ORDER BY a.rowid"
        ).bind(&task.task_id).bind(task.revision).bind(coordinator).fetch_all(self.pool.as_ref()).await?)
    }

    pub(crate) async fn team_snapshot(&self, task: &Task) -> Result<Vec<Task>> {
        let mut db = self.pool.acquire().await?;
        snapshot(&mut db, &task.task_id).await
    }

    // Keep the existing task/question address, including on group replies.
    // The coordinator phrases the question. Only its intended child receives
    // the answer, and only that child's revision is allowed to act on it.
    pub(crate) async fn report_team(
        &self,
        lease: &TaskLease,
        seen: &[Task],
        text: &str,
    ) -> Result<()> {
        required(text)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let root = leased(&mut tx, lease).await?;
        if root.coordinator_run_id.is_none() {
            return Err(stale());
        }
        let current = snapshot(&mut tx, &root.task_id).await?;
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM task_coordinator_ready WHERE root_id=?)",
        )
        .bind(&root.task_id)
        .fetch_one(&mut *tx)
        .await?;
        let unchanged = ready
            && seen.len() == current.len()
            && seen.iter().zip(&current).all(|(a, b)| {
                a.task_id == b.task_id
                    && a.revision == b.revision
                    && a.status == b.status
                    && a.question_id == b.question_id
                    && a.waiting_reason == b.waiting_reason
                    && a.result == b.result
            });
        let completed = unchanged && current.iter().all(|task| task.status == TaskStatus::Done);
        // Check the actual receipt while the lease is live and under the same
        // lock as completion. A generated link is never proof of a save.
        let mut with_link = String::new();
        if completed {
            let path = sqlx::query_scalar::<_, String>(
                "SELECT delivery_path FROM task_handoffs WHERE task_id=? AND revision=?
                 AND delivery_path IS NOT NULL",
            )
            .bind(&root.task_id)
            .bind(root.revision)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(path) = path {
                match delivery_file::confirmed(&mut tx, &root, &path).await {
                    Ok(url) => {
                        if !crate::safety::link_check::links_personal_file(text, &path) {
                            with_link = format!(
                                "{}\n\n{text}",
                                rushdino_common::rich_content::source_link(&path, &url)
                            );
                        }
                    }
                    Err(AppError::Conflict(reason)) => {
                        // Releasing the lease revokes outstanding device jobs.
                        // A write may already be underway, so require an explicit
                        // resume after checking My Space. Confirmed receipts above
                        // always win, including a save just before this transaction.
                        let pending: bool = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM space_local_jobs
                             WHERE task_run_id=? AND kind='create' AND state IN ('waiting_for_device','running'))",
                        ).bind(&root.run_id).fetch_one(&mut *tx).await?;
                        // Only a missing attempt qualifies for automatic repair.
                        let first = sqlx::query(
                            "UPDATE task_handoffs SET repair_draft=? WHERE task_id=? AND revision=?
                             AND repair_draft IS NULL",
                        )
                        .bind(text)
                        .bind(&root.task_id)
                        .bind(root.revision)
                        .execute(&mut *tx)
                        .await?
                        .rows_affected()
                            == 1;
                        lifecycle::complete_run(&mut tx, &root, text).await?;
                        sqlx::query(
                            "UPDATE tasks SET status='waiting',waiting_inputs=?,waiting_reason=?,
                             run_id=NULL,lease_token=NULL,lease_expires_at=NULL WHERE task_id=?",
                        )
                        .bind(first && !pending)
                        .bind(if pending {
                            delivery_file::UNCONFIRMED
                        } else {
                            &reason
                        })
                        .bind(&root.task_id)
                        .execute(&mut *tx)
                        .await?;
                        tx.commit().await?;
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        let text = if with_link.is_empty() {
            text
        } else {
            &with_link
        };
        lifecycle::complete_run(&mut tx, &root, text).await?;
        if completed {
            if artifacts::stale_outputs(&mut tx, &root.task_id).await? {
                return Err(AppError::Conflict(
                    "A shared output changed during review".into(),
                ));
            }
            review::submit(&mut tx, &root, text, None).await?;
            if root.review_mode == ReviewMode::Auto {
                delivery::enqueue(&mut tx, &root, None, text).await?;
            }
        } else if unchanged {
            let target = current.first().ok_or_else(stale)?;
            let question = target.question_id.clone().unwrap_or_else(id);
            let updated = sqlx::query(
                "UPDATE tasks SET pause_question=(question_id IS NULL),question_id=?
                WHERE task_id=? AND status='waiting' AND wake_at IS NULL AND waiting_inputs=0",
            )
            .bind(&question)
            .bind(&target.task_id)
            .execute(&mut *tx)
            .await?;
            if updated.rows_affected() != 1 {
                return Err(stale());
            }
            delivery::enqueue(&mut tx, target, Some(&question), text).await?;
        }
        let accepted = completed && root.review_mode == ReviewMode::Auto;
        let updated=sqlx::query("UPDATE tasks SET status=?,result=?,waiting_inputs=?,waiting_reason=?,
            run_id=NULL,lease_token=NULL,lease_expires_at=NULL WHERE task_id=? AND lease_expires_at>unixepoch()")
            .bind(if accepted {"done"} else {"waiting"}).bind(accepted.then_some(text))
            .bind(!completed).bind((!completed).then_some("Waiting for delegated tasks"))
            .bind(&root.task_id).execute(&mut *tx).await?;
        if updated.rows_affected() != 1 {
            return Err(stale());
        }
        if completed {
            dependencies::refresh(&mut tx, None, Some(&root.task_id)).await?;
        } else {
            dependencies::refresh(&mut tx, Some(&root.task_id), None).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

// Limit input to direct assignments and actual blockers, never the team's
// private histories. A real question gets priority over a paused worker.
async fn snapshot(db: &mut SqliteConnection, root: &str) -> Result<Vec<Task>> {
    Ok(sqlx::query_as(
        "SELECT t.* FROM task_team m JOIN task_state t ON t.task_id=m.task_id
        WHERE m.root_id=?1 AND (m.blocked OR EXISTS (SELECT 1 FROM task_dependencies e JOIN tasks r ON r.task_id=e.task_id AND r.revision=e.revision WHERE e.task_id=?1 AND e.input_id=t.task_id AND e.required=1))
        ORDER BY m.blocked DESC, t.question_id IS NOT NULL DESC, t.created_at,t.task_id",
    )
    .bind(root)
    .fetch_all(db)
    .await?)
}
