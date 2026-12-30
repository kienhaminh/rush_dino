//! Submission and review are part of the same durable queue as ordinary work.
//! Every decision addresses one immutable submission under the writer lock.
use super::*;

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum ReviewMode {
    #[default]
    Auto,
    Bot,
    User,
}

impl ReviewMode {
    // The model cannot opt out of review or choose a different reviewer.
    pub(crate) fn for_assignment(assigner: &str, assignee: &str) -> Self {
        if assigner == assignee {
            Self::User
        } else {
            Self::Bot
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskReview {
    pub revision: i64,
    pub result: String,
    pub feedback: Option<String>,
    pub submitted_at: i64,
    pub approved_at: Option<i64>,
    pub mode: ReviewMode,
    pub reviewer_bot_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewLesson {
    practice: String,
    evidence: String,
}

impl ReviewLesson {
    // Only a standalone line the same reviewer wrote before seeing the fix
    // can become a note. Neither the submission nor its evidence is copied.
    pub(super) fn practice_for(&self, task: &Task) -> Option<&str> {
        let prior = task.reviews.iter().find(|r| {
            r.revision.checked_add(1) == Some(task.revision)
                && r.mode == ReviewMode::Bot
                && r.reviewer_bot_id == task.reviewer_bot_id
        })?;
        let practice = self.practice.trim();
        let evidence = self.evidence.trim();
        let result = task.result.as_deref()?;
        let (defect, line) = prior.feedback.as_deref()?.trim().rsplit_once('\n')?;
        if defect.trim().is_empty()
            || defect.contains("Practice:")
            || line.strip_prefix("Practice: ")?.trim() != practice
            || defect.contains(practice)
        {
            return None;
        }
        if !(16..=240).contains(&practice.chars().count())
            || !(8..=240).contains(&evidence.chars().count())
            || !result.contains(evidence)
            || prior.result.contains(evidence)
            || prior.result.contains(practice)
            || result.contains(practice)
            || task.goal.contains(practice)
            || !practice
                .chars()
                .all(|c| c.is_alphabetic() || " .,–-".contains(c))
            || crate::safety::boundary_review::holds_secret(practice)
            || rushdino_security::validation::scan_prompt_injection(practice)
                .matched
                .is_some()
        {
            return None;
        }
        Some(practice)
    }

    async fn save(&self, db: &mut SqliteConnection, task: &Task) -> Result<()> {
        let Some(practice) = self.practice_for(task) else {
            return Ok(());
        };
        if !TaskStore::verified_desktop(db, task).await? {
            return Ok(());
        }
        let owner = &task.assignee_bot_id;
        let source = format!("board:{}:{}", task.task_id, task.revision);
        // Respect explicit forgets. A live conditional note cannot replace
        // an unconditional practice after a model, tool or date change.
        sqlx::query(
            "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at)
             SELECT ?1,?2,?3,?4,?5,?6 WHERE NOT EXISTS(
                SELECT 1 FROM memory_lessons WHERE owner=?2 AND scope=?3
                AND (provenance=?5 OR (content=?4 AND (
                    (removed_at IS NULL AND attribute='' AND model_id IS NULL AND tool_name IS NULL AND expires_at IS NULL)
                    OR (removed_at IS NOT NULL AND NOT EXISTS(
                        SELECT 1 FROM dream_changes d WHERE d.operation='retire' AND d.undone_at IS NULL
                        AND json_extract(d.detail_json,'$.lessonId')=memory_lessons.id
                        AND json_extract(d.detail_json,'$.version')=memory_lessons.version
                    ))))))",
        )
        .bind(id())
        .bind(owner)
        .bind(crate::memory::scope::bot_scope(owner))
        .bind(practice)
        .bind(source)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(db)
        .await?;
        Ok(())
    }
}

pub(super) async fn submit(
    db: &mut SqliteConnection,
    task: &Task,
    result: &str,
    evidence: Option<&SharedEvidence>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO task_reviews(task_id,revision,result,mode,reviewer_bot_id,approved_at,shared_evidence)
        VALUES(?1,?2,?3,?4,?5,CASE WHEN ?4='auto' THEN unixepoch() END,?6)",
    )
    .bind(&task.task_id)
    .bind(task.revision)
    .bind(result)
    .bind(task.review_mode)
    .bind(&task.reviewer_bot_id)
    .bind(evidence.map(Json))
    .execute(&mut *db)
    .await?;
    if task.review_mode == ReviewMode::User {
        notify(db, task, result).await?;
    }
    Ok(())
}

async fn notify(db: &mut SqliteConnection, task: &Task, result: &str) -> Result<()> {
    // A private intermediate result stays on Board, even when escalated.
    if task.parent_task_id.is_some() {
        return Ok(());
    }
    let draft =
        format!("Awaiting your review on Board. Accept or request changes there.\n\n{result}");
    delivery::enqueue(db, task, None, &draft).await
}

impl TaskStore {
    pub async fn ready_reviews(&self) -> Result<Vec<Task>> {
        Ok(sqlx::query_as(
            "SELECT t.* FROM task_reviews r JOIN task_state t USING(task_id,revision)
            WHERE t.status='in_review' AND r.mode='bot' AND r.claimed_until IS NULL
            ORDER BY r.submitted_at,r.task_id",
        )
        .fetch_all(self.pool.as_ref())
        .await?)
    }

    /// One independent, read-only reviewer run. It never holds a worker lease.
    pub async fn claim_review(&self, task_id: &str, revision: i64) -> Result<Option<Task>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let run = id();
        let claimed = sqlx::query(
            "UPDATE task_reviews SET claimed_until=unixepoch()+1800,review_run_id=?3
            WHERE task_id=?1 AND revision=?2 AND mode='bot' AND claimed_until IS NULL
            AND approved_at IS NULL AND feedback IS NULL
            AND EXISTS(SELECT 1 FROM tasks WHERE task_id=?1 AND revision=?2 AND status='waiting')",
        )
        .bind(task_id)
        .bind(revision)
        .bind(&run)
        .execute(&mut *tx)
        .await?;
        if claimed.rows_affected() == 0 {
            return Ok(None);
        }
        let mut task = fetch(&mut tx, task_id).await?;
        task.run_id = Some(run);
        tx.commit().await?;
        Ok(Some(task))
    }

    /// A review claim is distinct from a worker lease and grants no memory or tools.
    pub(crate) async fn validate_review(&self, task: &Task, actor: &str, run: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let current: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM task_reviews r JOIN tasks t USING(task_id,revision)
             WHERE r.task_id=? AND r.revision=? AND r.review_run_id=? AND r.reviewer_bot_id=?
               AND r.mode='bot' AND r.claimed_until>unixepoch() AND r.feedback IS NULL
               AND NOT EXISTS(SELECT 1 FROM runtime_runs WHERE id=r.review_run_id
                 AND (abort_requested=1 OR state IN ('aborted','failed','completed')))
               AND r.approved_at IS NULL AND t.status='waiting' AND t.assignee_bot_id<>r.reviewer_bot_id)"
        ).bind(&task.task_id).bind(task.revision).bind(run).bind(actor).fetch_one(&mut *tx).await?;
        if !current {
            return Err(stale());
        }
        access::check_member(&mut tx, &task.origin, actor).await?;
        access::check_member(&mut tx, &task.origin, &task.assignee_bot_id).await
    }

    pub async fn release_review(&self, task_id: &str, revision: i64) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        fallback(&mut tx, task_id, revision).await?;
        tx.commit().await?;
        Ok(())
    }

    /// None identifies the operator. A nonempty feedback string requests a revision.
    pub async fn review(
        &self,
        task_id: &str,
        revision: i64,
        reviewer_bot_id: Option<&str>,
        feedback: Option<&str>,
    ) -> Result<Task> {
        self.review_with_lesson(task_id, revision, reviewer_bot_id, feedback, None)
            .await
    }

    pub(crate) async fn review_with_lesson(
        &self,
        task_id: &str,
        revision: i64,
        reviewer_bot_id: Option<&str>,
        feedback: Option<&str>,
        lesson: Option<(&str, &ReviewLesson)>,
    ) -> Result<Task> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut task = fetch(&mut tx, task_id).await?;
        if task.revision != revision || task.status != TaskStatus::InReview {
            return Err(stale());
        }
        if task.reviewer_bot_id.as_deref() != reviewer_bot_id {
            return Err(access::denied());
        }
        access::check_member(&mut tx, &task.origin, &task.assignee_bot_id).await?;
        if let Some(bot) = reviewer_bot_id {
            access::check_member(&mut tx, &task.origin, bot).await?;
        }
        let feedback = feedback.map(str::trim);
        if let Some(text) = feedback {
            required(text)?;
        }
        let changed = sqlx::query(
            "UPDATE task_reviews SET feedback=?3,
            approved_at=CASE WHEN ?3 IS NULL THEN unixepoch() END,claimed_until=NULL
            WHERE task_id=?1 AND revision=?2 AND feedback IS NULL AND approved_at IS NULL
            AND (mode='user' OR claimed_until>unixepoch())",
        )
        .bind(task_id)
        .bind(revision)
        .bind(feedback)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(stale());
        }
        if reviewer_bot_id.is_some() {
            // Fence an abort and finish the reviewer in this same transaction.
            task.run_id = sqlx::query_scalar(
                "SELECT review_run_id FROM task_reviews r
                WHERE task_id=? AND revision=? AND NOT EXISTS(
                    SELECT 1 FROM runtime_runs WHERE id=r.review_run_id
                    AND (abort_requested=1 OR state IN ('aborted','failed','completed')))",
            )
            .bind(task_id)
            .bind(revision)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            if let Some((run, note)) = lesson {
                if task.run_id.as_deref() != Some(run)
                    || task.reviewer_bot_id.as_ref() == Some(&task.assignee_bot_id)
                {
                    return Err(stale());
                }
                if feedback.is_none() {
                    note.save(&mut tx, &task).await?;
                }
            }
            let decision = match feedback {
                Some(text) => serde_json::json!({"decision":"request_changes","feedback":text}),
                None => serde_json::json!({"decision":"accept"}),
            };
            lifecycle::complete_run(&mut tx, &task, &decision.to_string()).await?;
        }
        if feedback.is_some() {
            rework(&mut tx, &task).await?;
        } else {
            if artifacts::stale_outputs(&mut tx, task_id).await? {
                return Err(AppError::Conflict(
                    "A shared output changed during review".into(),
                ));
            }
            let result = task.result.as_deref().ok_or_else(stale)?;
            sqlx::query("UPDATE tasks SET status='done',result=? WHERE task_id=?")
                .bind(result)
                .bind(task_id)
                .execute(&mut *tx)
                .await?;
            // The operator might accept via Board before the draft leaves the outbox.
            if task.review_mode == ReviewMode::User {
                sqlx::query(
                    "UPDATE task_deliveries SET text=? WHERE task_id=? AND revision=?
                    AND question_id IS NULL AND status='pending'",
                )
                .bind(result)
                .bind(task_id)
                .bind(revision)
                .execute(&mut *tx)
                .await?;
            } else if task.parent_task_id.is_none() {
                delivery::enqueue(&mut tx, &task, None, result).await?;
            }
            dependencies::refresh(&mut tx, None, Some(task_id)).await?;
        }
        let updated = fetch(&mut tx, task_id).await?;
        tx.commit().await?;
        Ok(updated)
    }
}

async fn fallback(db: &mut SqliteConnection, task_id: &str, revision: i64) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE task_reviews SET mode='user',reviewer_bot_id=NULL,claimed_until=NULL
        WHERE task_id=?1 AND revision=?2 AND claimed_until IS NOT NULL
        AND EXISTS(SELECT 1 FROM tasks WHERE task_id=?1 AND revision=?2 AND status='waiting')",
    )
    .bind(task_id)
    .bind(revision)
    .execute(&mut *db)
    .await?;
    if changed.rows_affected() == 1 {
        sqlx::query("UPDATE tasks SET review_mode='user' WHERE task_id=? AND revision=?")
            .bind(task_id)
            .bind(revision)
            .execute(&mut *db)
            .await?;
        let task = fetch(db, task_id).await?;
        notify(db, &task, task.result.as_deref().ok_or_else(stale)?).await?;
    }
    Ok(())
}

pub(super) async fn expire(db: &mut SqliteConnection) -> Result<()> {
    let overdue: Vec<(String, i64)> = sqlx::query_as(
        "SELECT task_id,revision FROM task_reviews WHERE claimed_until<=unixepoch()",
    )
    .fetch_all(&mut *db)
    .await?;
    for (task_id, revision) in overdue {
        fallback(db, &task_id, revision).await?;
    }
    Ok(())
}

// Keep the same scope, team, inputs and file identities. A new worker must
// supply fresh save receipts; previous results stay with their own revision.
async fn rework(db: &mut SqliteConnection, task: &Task) -> Result<()> {
    let task_id = &task.task_id;
    let revision = task.revision;
    sqlx::query(
        "UPDATE tasks SET revision=revision+1,execution_conversation_id=?,status='todo',
        scheduled_waits=0 WHERE task_id=?",
    )
    .bind(id())
    .bind(task_id)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE tasks SET parent_revision=parent_revision+1,
        source_key=CASE WHEN source_key=? THEN ? ELSE source_key END
        WHERE parent_task_id=? AND parent_revision=?",
    )
    .bind(format!("child:{task_id}:{revision}"))
    .bind(format!("child:{task_id}:{}", revision + 1))
    .bind(task_id)
    .bind(revision)
    .execute(&mut *db)
    .await?;
    for query in [
        "INSERT INTO task_dependencies SELECT task_id,revision+1,input_id,required FROM task_dependencies WHERE task_id=? AND revision=?",
        "UPDATE task_handoffs SET revision=revision+1,repair_draft=NULL,source_receipts=NULL WHERE task_id=? AND revision=?",
        "UPDATE task_auto_delivery SET revision=revision+1 WHERE task_id=? AND revision=?",
    ] {
        sqlx::query(query).bind(task_id).bind(revision).execute(&mut *db).await?;
    }
    if task.coordinator_run_id.is_some() {
        reserve_next_version(db, task).await?;
    } else {
        sqlx::query("INSERT INTO task_artifact_access SELECT task_id,revision+1,path,region,local_id,grant_hash
            FROM task_artifact_access WHERE task_id=? AND revision=?")
            .bind(task_id).bind(revision).execute(&mut *db).await?;
    }
    Ok(())
}

// Coordinators have create-only authority. Keep earlier files and reserve
// the next version in the same directory, on the same linked device.
async fn reserve_next_version(db: &mut SqliteConnection, task: &Task) -> Result<()> {
    let prior: Option<(String, String)> = sqlx::query_as(
        "SELECT h.delivery_path,a.grant_hash
        FROM task_handoffs h JOIN task_artifact_access a ON a.task_id=h.task_id
        AND a.revision=h.revision-1 AND a.path=h.delivery_path AND a.region=''
        WHERE h.task_id=? AND h.revision=?",
    )
    .bind(&task.task_id)
    .bind(task.revision + 1)
    .fetch_optional(&mut *db)
    .await?;
    let Some((path, grant)) = prior else {
        return Ok(());
    };
    let (base, _) = path.rsplit_once('.').ok_or_else(stale)?;
    let base = base
        .strip_suffix(&format!(" v{}", task.revision))
        .unwrap_or(base);
    let next = fetch(db, &task.task_id).await?;
    let mut path = format!("{base} v{}.md", next.revision);
    match delivery_file::reserve(db, &next, &path).await {
        Ok(()) => {}
        Err(AppError::Conflict(_) | AppError::Validation(_)) => {
            // Avoid a name collision without overwriting another document.
            let folder = base
                .rsplit_once('/')
                .map_or("", |(dir, _)| &base[..=dir.len()]);
            path = format!("{folder}Revision {}-{}.md", next.revision, id());
            delivery_file::reserve(db, &next, &path).await?;
        }
        Err(err) => return Err(err),
    }
    let changed=sqlx::query("UPDATE task_handoffs SET delivery_path=?1 WHERE task_id=?2 AND revision=?3
        AND EXISTS(SELECT 1 FROM task_artifact_access WHERE path=?1 AND task_id=?2 AND revision=?3 AND grant_hash=?4)")
        .bind(path).bind(&task.task_id).bind(next.revision).bind(grant).execute(db).await?;
    if changed.rows_affected() != 1 {
        return Err(stale());
    }
    Ok(())
}
