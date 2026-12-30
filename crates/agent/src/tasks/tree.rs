use super::{lifecycle::leased, *};

pub(super) async fn check_budget(
    db: &mut SqliteConnection,
    parent: &Task,
    key: &str,
) -> Result<()> {
    // Bound the entire tree, including cancelled attempts. A replay of
    // an admitted key still resolves to its existing row at the limit.
    let over_budget:bool=sqlx::query_scalar(
            "WITH RECURSIVE ancestors(id,parent) AS (
                SELECT task_id,parent_task_id FROM tasks WHERE task_id=?1
                UNION ALL SELECT t.task_id,t.parent_task_id FROM tasks t JOIN ancestors a ON a.parent=t.task_id),
            branch(id) AS (SELECT id FROM ancestors WHERE parent IS NULL
                UNION ALL SELECT t.task_id FROM tasks t JOIN branch b ON t.parent_task_id=b.id)
            SELECT ((SELECT count(*) FROM branch)>=33 OR (SELECT count(*) FROM ancestors)>8)
                AND NOT EXISTS(SELECT 1 FROM tasks WHERE parent_task_id=?1 AND parent_revision=?2 AND objective_key=?3)")
            .bind(&parent.task_id).bind(parent.revision).bind(key).fetch_one(db).await?;
    if over_budget {
        return Err(AppError::Conflict(
            "Task limit reached (32 descendants or 8 levels)".into(),
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Change<'a> {
    Cancel,
    Revise(&'a str, &'a [String], media::Files<'a>, TaskSpec<'a>),
    Reassign(&'a str),
}

impl TaskStore {
    pub async fn children(&self, parent_id: &str) -> Result<Vec<Task>> {
        Ok(sqlx::query_as("SELECT * FROM task_state WHERE parent_task_id=?1 AND parent_revision=(SELECT revision FROM tasks WHERE task_id=?1) ORDER BY created_at,task_id")
            .bind(parent_id).fetch_all(self.pool.as_ref()).await?)
    }

    /// Grouping creates no implicit dependency.
    pub async fn create_child(
        &self,
        lease: &TaskLease,
        key: &str,
        goal: &str,
        bot_id: &str,
    ) -> Result<Task> {
        self.create_child_with_files(lease, key, goal, bot_id, &[], None)
            .await
    }

    pub(crate) async fn create_child_with_files<'a>(
        &self,
        lease: &TaskLease,
        key: &str,
        goal: &str,
        bot_id: &str,
        files: &[String],
        spec: impl Into<TaskSpec<'a>>,
    ) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let parent = leased(&mut tx, lease).await?;
        check_budget(&mut tx, &parent, key).await?;
        let spec = spec.into();
        // A worker may pass only its own assignments or inputs it already sees.
        for id in spec.depends_on.iter().chain(spec.reference_ids) {
            if !parent.depends_on.contains(id) && !parent.reference_ids.contains(id)
              && !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM tasks WHERE task_id=? AND parent_task_id=? AND parent_revision=?)")
                .bind(id).bind(&parent.task_id).bind(parent.revision).fetch_one(&mut *tx).await? {
                return Err(access::denied());
            }
        }
        let input = NewTask {
            origin: parent.origin.clone(),
            objective_key: key.into(),
            goal: goal.into(),
            assignee_bot_id: bot_id.into(),
            space_id: parent.space_id.clone(),
            due_at: parent.due_at,
        };
        let task = insert(
            &mut tx,
            &input,
            Some(&parent),
            media::Files {
                paths: files,
                operator: None,
            },
            spec,
        )
        .await?;
        tx.commit().await?;
        Ok(task)
    }

    pub async fn cancel(&self, task_id: &str, revision: i64) -> Result<Task> {
        self.change(task_id, revision, Change::Cancel).await
    }
    pub async fn reassign_task(&self, task_id: &str, revision: i64, bot_id: &str) -> Result<Task> {
        required(bot_id)?;
        self.change(task_id, revision, Change::Reassign(bot_id))
            .await
    }
    pub async fn revise(&self, task_id: &str, revision: i64, goal: &str) -> Result<Task> {
        self.revise_retaining(task_id, revision, goal, &[]).await
    }
    pub async fn revise_retaining(
        &self,
        task_id: &str,
        revision: i64,
        goal: &str,
        keep: &[String],
    ) -> Result<Task> {
        self.revise_with_files(task_id, revision, goal, keep, media::Files::default(), None)
            .await
    }

    pub(crate) async fn revise_with_files<'a>(
        &self,
        task_id: &str,
        revision: i64,
        goal: &str,
        keep: &[String],
        files: media::Files<'_>,
        spec: impl Into<TaskSpec<'a>>,
    ) -> Result<Task> {
        required(goal)?;
        self.change(
            task_id,
            revision,
            Change::Revise(goal, keep, files, spec.into()),
        )
        .await
    }

    async fn change(&self, task_id: &str, revision: i64, change: Change<'_>) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let task = fetch(&mut tx, task_id).await?;
        if task.revision != revision
            || matches!(task.status, TaskStatus::Cancelled | TaskStatus::Done)
        {
            return Err(stale());
        }
        if task.mode == TaskMode::Tracking {
            match &change {
                Change::Cancel => (),
                Change::Revise(_, keep, files, spec)
                    if keep.is_empty()
                        && files.paths.is_empty()
                        && spec.artifacts.is_empty()
                        && spec.depends_on.is_empty()
                        && spec.reference_ids.is_empty() => {}
                _ => {
                    return Err(AppError::Validation(
                        "Activate the tracked task before assigning work or granting access."
                            .into(),
                    ))
                }
            }
        }
        if !matches!(change, Change::Cancel) {
            let actor = match change {
                Change::Reassign(next) => next,
                _ => &task.assignee_bot_id,
            };
            access::check_member(&mut tx, &task.origin, actor).await?;
        }
        let mut goal = task.goal.as_str();
        let mut mode = task.review_mode;
        let mut bot = task.assignee_bot_id.as_str();
        let mut state = TaskStatus::Todo;
        let key = format!("child:{task_id}:{}", revision + 1);
        match change {
            Change::Cancel => state = TaskStatus::Cancelled,
            Change::Reassign(next) => {
                if task.coordinator_run_id.is_some() {
                    return Err(AppError::Conflict(
                        "Reassign an individual deliverable. The original bot coordinates the reply.".into(),
                    ));
                }
                if sqlx::query_scalar::<_,bool>(
                    "SELECT EXISTS(SELECT 1 FROM task_artifact_access WHERE task_id=? AND revision=?)",
                ).bind(task_id).bind(revision).fetch_one(&mut *tx).await? {
                    return Err(AppError::Conflict("Revise the task to remove edit access before reassigning it.".into()));
                }
                bot = next;
                if task.parent_task_id.is_some() {
                    mode = if task.created_by == bot {
                        ReviewMode::Auto
                    } else {
                        ReviewMode::Bot
                    };
                } else if mode == ReviewMode::Bot && task.created_by == bot {
                    mode = ReviewMode::User;
                }
                sqlx::query(
                    "UPDATE tasks SET parent_revision=parent_revision+1,source_key=?
                    WHERE parent_task_id=? AND parent_revision=?",
                )
                .bind(&key)
                .bind(task_id)
                .bind(revision)
                .execute(&mut *tx)
                .await?;
            }
            Change::Revise(next, keep, files, spec) => {
                sqlx::query("DELETE FROM task_file_access WHERE task_id=?")
                    .bind(task_id)
                    .execute(&mut *tx)
                    .await?;
                media::bind(&mut tx, &task, files).await?;
                sqlx::query(
                    "UPDATE tasks SET files=?,title=COALESCE(?,title),acceptance=?,coordinator_run_id=NULL WHERE task_id=?",
                )
                .bind(Json(files.paths))
                .bind(spec.title)
                .bind(spec.acceptance)
                .bind(task_id)
                .execute(&mut *tx)
                .await?;
                goal = next;
                for child_id in keep {
                    let retained=sqlx::query("UPDATE tasks SET parent_revision=parent_revision+1,source_key=?
                        WHERE parent_task_id=? AND parent_revision=? AND task_id=? AND status='done'")
                        .bind(&key).bind(task_id).bind(revision).bind(child_id).execute(&mut *tx).await?;
                    if retained.rows_affected() != 1 {
                        return Err(stale());
                    }
                }
            }
        }
        // Detach previous results without deleting evidence. Revoke every
        // nonterminal descendant except producers shared outside that scope
        // or retained by the new revision, including their prerequisites.
        let retained = match change {
            Change::Revise(_, _, _, spec) => spec.depends_on,
            _ => &[],
        };
        let cancelled:Vec<String> = sqlx::query_scalar("WITH RECURSIVE branch(id) AS (
            SELECT task_id FROM tasks WHERE parent_task_id=?1 AND parent_revision=?2
            UNION ALL SELECT t.task_id FROM tasks t JOIN branch b ON t.parent_task_id=b.id),
            shared(id) AS (
                SELECT value FROM json_each(?3)
                UNION SELECT d.input_id FROM task_dependencies d JOIN tasks c ON c.task_id=d.task_id AND c.revision=d.revision
                WHERE d.required=1 AND c.task_id<>?1 AND c.task_id NOT IN (SELECT id FROM branch)
                AND c.status NOT IN ('cancelled','done')
                UNION SELECT d.input_id FROM shared s JOIN tasks t ON t.task_id=s.id
                JOIN task_dependencies d ON d.task_id=t.task_id AND d.revision=t.revision AND d.required=1)
            UPDATE tasks SET status='cancelled',revision=revision+1,run_id=NULL,lease_token=NULL,lease_expires_at=NULL,
                waiting_reason=NULL,waiting_inputs=0,wake_at=NULL,question_id=NULL
            WHERE task_id IN (SELECT id FROM branch) AND task_id NOT IN (SELECT id FROM shared)
            AND status NOT IN ('done','cancelled') RETURNING task_id")
            .bind(task_id).bind(revision).bind(Json(retained)).fetch_all(&mut *tx).await?;
        for id in cancelled {
            dependencies::refresh(&mut tx, None, Some(&id)).await?;
        }
        sqlx::query("UPDATE tasks SET status=?,revision=revision+1,goal=?,assignee_bot_id=?,review_mode=?,execution_conversation_id=?,
            run_id=NULL,lease_token=NULL,lease_expires_at=NULL,waiting_reason=NULL,waiting_inputs=0,
            wake_at=NULL,question_id=NULL,pause_question=0,answer=NULL,scheduled_waits=0 WHERE task_id=?")
            .bind(state).bind(goal).bind(bot).bind(mode).bind(id()).bind(task_id).execute(&mut *tx).await?;
        let updated = fetch(&mut tx, task_id).await?;
        let updated = match change {
            Change::Cancel => {
                dependencies::refresh(&mut tx, None, Some(task_id)).await?;
                updated
            }
            Change::Revise(_, keep, files, spec) => {
                for id in keep {
                    if !spec.depends_on.contains(id) && !spec.reference_ids.contains(id) {
                        dependencies::link(&mut tx, &updated, id, false).await?;
                    }
                }
                dependencies::configure(&mut tx, &updated, spec, files).await?
            }
            Change::Reassign(_) => {
                sqlx::query("INSERT INTO task_dependencies SELECT task_id,revision+1,input_id,required FROM task_dependencies WHERE task_id=? AND revision=?")
                    .bind(task_id).bind(revision).execute(&mut *tx).await?;
                if !task.depends_on.is_empty() {
                    sqlx::query(
                        "UPDATE tasks SET status='waiting',waiting_inputs=1 WHERE task_id=?",
                    )
                    .bind(task_id)
                    .execute(&mut *tx)
                    .await?;
                    dependencies::refresh(&mut tx, Some(task_id), None).await?;
                }
                fetch(&mut tx, task_id).await?
            }
        };
        tx.commit().await?;
        Ok(updated)
    }
}
