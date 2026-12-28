//! A promised synthesis belongs to the original bot. Only the coordinator
//! receives the empty file identity that permits a create on the linked device.
use super::{access::denied, *};
use crate::safety::link_check::{space_file_link, PERSONAL_SPACE_ID};

pub(super) fn eligible(task: &Task, files: media::Files<'_>) -> bool {
    let Some((ctx, Some(_))) = files.operator else {
        return false;
    };
    crate::team_ops::is_operator_turn(ctx)
        && task.origin.channel == "desktop"
        && task.origin.requester_id == "local"
        && task.origin.account_id.is_none()
        && task.origin.thread_id.is_none()
        && task.parent_task_id.is_none()
        && task.coordinator_run_id.is_some()
        && task.coordinator_run_id == ctx.run_id
        && task.assignee_bot_id == task.origin.reply_bot_id
        && ctx.actor() == task.assignee_bot_id
        && ctx.conversation_id.as_deref() == Some(&task.origin.conversation_id)
        && !ctx.space_binding.is_pinned_folder()
        && ctx.space_binding.space_id() == task.space_id.as_deref()
        && task
            .space_id
            .as_deref()
            .is_none_or(|id| id == PERSONAL_SPACE_ID)
}

/// Caller holds the writer lock for the handoff or the final choice.
pub(super) async fn reserve(db: &mut SqliteConnection, task: &Task, path: &str) -> Result<()> {
    if !valid_document(path) {
        return Err(AppError::Validation(
            "Choose a new Markdown (.md) path in My Space.".into(),
        ));
    }
    let reserved = sqlx::query(
        "INSERT INTO task_artifact_access(task_id,revision,path,region,local_id,grant_hash)
         SELECT ?1,?2,?3,'','',g.token_hash FROM space_local_grants g
         WHERE g.space_id=?4 AND NOT EXISTS (
             SELECT 1 FROM space_local_entries WHERE space_id=?4 AND active=1 AND path=?3 COLLATE NOCASE)
         AND NOT EXISTS (
             SELECT 1 FROM space_local_entries WHERE space_id=?4 AND active=1 AND kind!='folder'
               AND substr(?3,1,length(path)+1)=(path || '/') COLLATE NOCASE)
         AND NOT EXISTS (
             SELECT 1 FROM task_artifact_access a JOIN tasks t USING(task_id,revision)
             WHERE a.path=?3 COLLATE NOCASE AND a.grant_hash=g.token_hash
               AND t.status IN ('todo','waiting','in_progress'))",
    )
    .bind(&task.task_id)
    .bind(task.revision)
    .bind(path)
    .bind(PERSONAL_SPACE_ID)
    .execute(db)
    .await?;
    if reserved.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "Choose an unused .md path in a linked My Space folder.".into(),
        ));
    }
    Ok(())
}

/// Check the original device grant and live synthesis lease. An explicit
/// reservation cannot be redirected, including by a retry after a crash.
pub(super) async fn authorize(
    db: &mut SqliteConnection,
    ctx: &crate::tool_contract::ToolContext,
    path: &str,
) -> Result<Task> {
    if ctx.trigger != crate::runtime_context::RunTrigger::TaskCoordinator
        || ctx.turn != crate::caller::TurnAuthority::Background
        || !valid_document(path)
    {
        return Err(denied());
    }
    sqlx::query_as("SELECT t.* FROM task_state t JOIN task_handoffs h USING(task_id,revision)
        JOIN task_coordinator_ready ready ON ready.root_id=t.task_id
        WHERE t.coordinator_run_id IS NOT NULL AND t.run_id=?1 AND t.assignee_bot_id=?2
        AND t.execution_conversation_id=?3 AND t.status='in_progress' AND t.lease_expires_at>unixepoch()
        AND NOT EXISTS(SELECT 1 FROM runtime_runs WHERE id=?1 AND (abort_requested=1 OR state IN ('aborted','failed','completed')))
        AND NOT EXISTS(SELECT 1 FROM task_team m WHERE m.root_id=t.task_id AND m.blocked)
        AND ((h.delivery_path IS NULL AND EXISTS(
           SELECT 1 FROM task_auto_delivery a JOIN space_local_grants g ON a.grant_hash=g.token_hash
           WHERE a.task_id=t.task_id AND a.revision=t.revision AND g.space_id=?4))
          OR (h.delivery_path=?5 AND EXISTS(
           SELECT 1 FROM active_artifact_access a WHERE a.task_id=t.task_id AND a.revision=t.revision
             AND a.space_id=?4 AND a.path=?5 AND a.local_id='' AND a.region='')))")
        .bind(&ctx.run_id).bind(ctx.actor()).bind(&ctx.conversation_id).bind(PERSONAL_SPACE_ID).bind(path)
        .fetch_optional(db).await?.ok_or_else(denied)
}

/// Freeze a coordinator's single output before submitting the device job.
/// Once selected, completion requires the same receipt as a preselected file.
pub async fn reserve_delivery(ctx: &crate::tool_contract::ToolContext, path: &str) -> Result<()> {
    let pool = ctx.run_pool.as_deref().ok_or_else(denied)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let task = authorize(&mut tx, ctx, path).await?;
    let selected = sqlx::query("UPDATE task_handoffs SET delivery_path=? WHERE task_id=? AND revision=? AND delivery_path IS NULL")
        .bind(path).bind(&task.task_id).bind(task.revision).execute(&mut *tx).await?;
    if selected.rows_affected() == 1 {
        reserve(&mut tx, &task, path).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(super) const UNCONFIRMED: &str =
    "Desktop did not confirm the save. Reconnect Desktop and check My Space before resuming this task.";

/// The device exchanges the empty identity for a stable file ID and records
/// the result atomically. A catalog entry alone is never a successful save.
pub(super) async fn confirmed(
    db: &mut SqliteConnection,
    task: &Task,
    path: &str,
) -> Result<String> {
    let fresh: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM active_artifact_access a
            JOIN task_handoffs h USING(task_id,revision)
            JOIN task_artifact_results r USING(task_id,revision,path,region,local_id)
            WHERE a.task_id=?1 AND a.revision=?2 AND a.run_id=?3 AND a.space_id=?4
              AND a.path=?5 AND h.delivery_path=a.path AND a.region='' AND a.local_id!=''
              AND a.size>0 AND a.modified_at=r.modified_at AND r.modified_at!='' AND r.operation_id!='')",
    )
    .bind(&task.task_id)
    .bind(task.revision)
    .bind(&task.run_id)
    .bind(PERSONAL_SPACE_ID)
    .bind(path)
    .fetch_one(db)
    .await?;
    if !fresh {
        return Err(AppError::Conflict(
            "The promised Markdown file needs a confirmed, current Desktop save.".into(),
        ));
    }
    Ok(space_file_link(PERSONAL_SPACE_ID, path))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{caller::TurnAuthority, tool_contract::ToolContext};

    async fn assign(store: &TaskStore, ctx: &ToolContext, path: &str) -> Result<Task> {
        delegate(store, ctx, Some(path), "luna").await
    }

    async fn delegate(
        store: &TaskStore,
        ctx: &ToolContext,
        delivery: Option<&str>,
        assignee: &str,
    ) -> Result<Task> {
        let request = "Save the final report in QA69";
        store
            .delegate(
                NewTask {
                    origin: TaskOrigin {
                        channel: "desktop".into(),
                        conversation_id: "chat".into(),
                        account_id: None,
                        thread_id: None,
                        reply_bot_id: "luna".into(),
                        requester_id: "local".into(),
                        source_message_id: "direct".into(),
                    },
                    objective_key: format!("research-{assignee}"),
                    goal: "Gather the evidence".into(),
                    assignee_bot_id: assignee.into(),
                    space_id: None,
                    due_at: None,
                },
                Some("direct"),
                Some(request),
                Some("Research and save the synthesis"),
                media::Files {
                    paths: &[],
                    operator: Some((ctx, Some(request))),
                },
                TaskSpec {
                    delivery,
                    ..Default::default()
                },
            )
            .await
    }

    const PATH: &str = "QA69/Final report.md";

    async fn fixture() -> Result<(TaskStore, ToolContext)> {
        let pool = rushdino_common::test_db::memory_pool().await?;
        let store = TaskStore::new(Arc::new(pool.clone()));
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at)
            VALUES('direct','assistant','running','chat','test','p','m','now','now')")
            .execute(&pool).await?;
        sqlx::query("INSERT INTO spaces(id,name,path,managed) VALUES(?,'My Space','',1)")
            .bind(PERSONAL_SPACE_ID)
            .execute(&pool)
            .await?;
        sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES(?,'grant')")
            .bind(PERSONAL_SPACE_ID)
            .execute(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO space_local_entries(space_id,local_id,path,kind,modified_at)
            VALUES(?,'old','Old.md','file','v1')",
        )
        .bind(PERSONAL_SPACE_ID)
        .execute(&pool)
        .await?;
        let ctx = ToolContext {
            actor_id: "luna".into(),
            actor_is_main: true,
            turn: TurnAuthority::Operator,
            desktop_turn: true,
            conversation_id: Some("chat".into()),
            run_id: Some("direct".into()),
            ..Default::default()
        };
        Ok((store, ctx))
    }

    async fn folder(store: &TaskStore) -> Result<()> {
        sqlx::query(
            "INSERT INTO space_local_entries(space_id,local_id,path,kind)
            VALUES(?,'folder','QA69','folder')",
        )
        .bind(PERSONAL_SPACE_ID)
        .execute(store.pool.as_ref())
        .await?;
        Ok(())
    }

    #[tokio::test]
    async fn self_assignment_can_reserve_one_new_file_with_missing_parents() {
        let (store, mut ctx) = fixture().await.unwrap();
        let pool = store.pool.as_ref();
        let path = PATH;
        ctx.conversation_id = Some("other".into());
        assert!(assign(&store, &ctx, path).await.is_err());
        ctx.conversation_id = Some("chat".into());
        for bad in [
            "old.md",
            "OLD.md/nested/file.md",
            "QA69/../file.md",
            ".hidden.md",
            "result.txt",
        ] {
            assert!(assign(&store, &ctx, bad).await.is_err());
        }
        let worker = assign(&store, &ctx, path).await.unwrap();
        assert_eq!(
            assign(&store, &ctx, path).await.unwrap().task_id,
            worker.task_id
        );
        let root = worker.parent_task_id.unwrap();
        let grants: Vec<(String, String, String)> =
            sqlx::query_as("SELECT task_id,path,local_id FROM task_artifact_access")
                .fetch_all(pool)
                .await
                .unwrap();
        assert_eq!(grants, [(root.clone(), path.to_owned(), String::new())]);

        let parent = store.get(&root).await.unwrap().unwrap();
        let mut db = pool.acquire().await.unwrap();
        assert!(matches!(
            reserve(&mut db, &parent, "QA69/FINAL REPORT.md").await,
            Err(AppError::Conflict(_))
        ));
    }

    pub(in crate::tasks) async fn coordinator() -> Result<(TaskStore, TaskLease)> {
        let (store, ctx) = fixture().await?;
        folder(&store).await?;
        let worker = assign(&store, &ctx, PATH).await?;
        finish_worker(store, worker).await
    }

    async fn finish_worker(store: TaskStore, worker: Task) -> Result<(TaskStore, TaskLease)> {
        assert!(media::task_tools(&store.pool, &worker)
            .await?
            .contains(&"web_search"));
        let root = worker.parent_task_id.unwrap();
        let worker = store.claim(&worker.task_id, 1).await?.unwrap();
        store.complete(&worker, "evidence").await?;
        sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id='direct'")
            .execute(store.pool.as_ref())
            .await?;
        store.release_coordinators().await?;
        let lease = store.claim(&root, 1).await?.unwrap();
        Ok((store, lease))
    }

    fn synthesis_context(store: &TaskStore, task: &Task) -> ToolContext {
        ToolContext {
            actor_id: task.assignee_bot_id.clone(),
            conversation_id: Some(task.execution_conversation_id.clone()),
            run_id: task.run_id.clone(),
            run_pool: Some(store.pool.clone()),
            trigger: crate::runtime_context::RunTrigger::TaskCoordinator,
            turn: TurnAuthority::Background,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn only_explicit_auto_wraps_a_single_self_assignment_for_late_selection() {
        for mode in [None, Some("auto")] {
            let (store, ctx) = fixture().await.unwrap();
            let worker = delegate(&store, &ctx, mode, "luna").await.unwrap();
            if mode.is_some() {
                let root = store
                    .get(worker.parent_task_id.as_ref().unwrap())
                    .await
                    .unwrap()
                    .unwrap();
                assert!(store.handoff(&root).await.unwrap().unwrap().auto_delivery);
            } else {
                assert!(worker.parent_task_id.is_none());
                assert!(!media::task_tools(&store.pool, &worker)
                    .await
                    .unwrap()
                    .contains(&"artifact"));
            }
        }
    }

    #[tokio::test]
    async fn a_later_peer_cannot_expand_a_self_assignments_chat_scope() {
        let (store, ctx) = fixture().await.unwrap();
        let first = assign(&store, &ctx, "chat").await.unwrap();
        assert!(first.parent_task_id.is_none());
        assert!(delegate(&store, &ctx, Some(PATH), "reviewer")
            .await
            .is_err());
        let second = delegate(&store, &ctx, None, "reviewer").await.unwrap();
        let root = store
            .get(second.parent_task_id.as_ref().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            media::task_tools(&store.pool, &root).await.unwrap(),
            ["tasks"]
        );
    }

    #[tokio::test]
    async fn late_selection_is_single_use_and_requires_a_current_receipt() {
        for mode in [None, Some("auto")] {
            let (store, ctx) = fixture().await.unwrap();
            let worker = delegate(&store, &ctx, mode, "reviewer").await.unwrap();
            let (store, lease) = finish_worker(store, worker).await.unwrap();
            let root = &lease.task;
            let handoff = store.handoff(root).await.unwrap().unwrap();
            assert!(handoff.auto_delivery && handoff.delivery_path.is_none());
            let ctx = synthesis_context(&store, root);
            assert_eq!(
                media::task_tools(&store.pool, root).await.unwrap(),
                ["tasks", "artifact"]
            );
            for bad in [
                "Old.md",
                "../outside.md",
                "old.md/nested/file.md",
                "file.txt",
            ] {
                assert!(reserve_delivery(&ctx, bad).await.is_err());
            }
            reserve_delivery(&ctx, PATH).await.unwrap();
            reserve_delivery(&ctx, PATH).await.unwrap();
            assert!(reserve_delivery(&ctx, "alternate.md").await.is_err());
            assert_eq!(
                store
                    .handoff(root)
                    .await
                    .unwrap()
                    .unwrap()
                    .delivery_path
                    .as_deref(),
                Some(PATH)
            );
            let inputs = store.team_snapshot(root).await.unwrap();
            save(&store, root).await.unwrap();
            assert!(reserve_delivery(&ctx, PATH).await.is_err());
            store.report_team(&lease, &inputs, "Done").await.unwrap();
            assert!(crate::safety::link_check::links_personal_file(
                &store.pending_deliveries().await.unwrap()[0].text,
                PATH
            ));
        }
    }

    #[tokio::test]
    async fn explicit_chat_and_replaced_device_deny_late_selection() {
        for mode in ["chat", "auto"] {
            let (store, ctx) = fixture().await.unwrap();
            let worker = delegate(&store, &ctx, Some(mode), "reviewer")
                .await
                .unwrap();
            let (store, lease) = finish_worker(store, worker).await.unwrap();
            let root = &lease.task;
            if mode == "auto" {
                sqlx::query("UPDATE space_local_grants SET token_hash='replacement'")
                    .execute(store.pool.as_ref())
                    .await
                    .unwrap();
            }
            assert_eq!(
                media::task_tools(&store.pool, root).await.unwrap(),
                ["tasks"]
            );
            assert!(reserve_delivery(&synthesis_context(&store, root), PATH)
                .await
                .is_err());
            let inputs = store.team_snapshot(root).await.unwrap();
            store.report_team(&lease, &inputs, "Summary").await.unwrap();
            assert_eq!(store.pending_deliveries().await.unwrap()[0].text, "Summary");
        }
    }

    async fn save(store: &TaskStore, task: &Task) -> Result<()> {
        let path = PATH;
        let mut db = store.pool.acquire().await?;
        assert!(confirmed(&mut db, task, path).await.is_err());

        // Simulate the identity exchange and receipt persisted by Desktop.
        sqlx::query(
            "INSERT INTO space_local_entries(space_id,local_id,path,kind,modified_at,size)
            VALUES(?,'new',?,'file','v1',0)",
        )
        .bind(PERSONAL_SPACE_ID)
        .bind(path)
        .execute(&mut *db)
        .await?;
        sqlx::query("UPDATE task_artifact_access SET local_id='new'")
            .execute(&mut *db)
            .await?;
        assert!(confirmed(&mut db, task, path).await.is_err());
        sqlx::query("INSERT INTO task_artifact_results(task_id,revision,path,region,local_id,modified_at,operation_id)
            VALUES(?,1,?,'','new','v1','save')")
            .bind(&task.task_id).bind(path).execute(&mut *db).await?;
        assert!(confirmed(&mut db, task, path).await.is_err());
        sqlx::query("UPDATE space_local_entries SET size=12 WHERE local_id='new'")
            .execute(&mut *db)
            .await?;
        assert_eq!(
            confirmed(&mut db, task, path).await?,
            space_file_link(PERSONAL_SPACE_ID, path)
        );
        Ok(())
    }

    #[tokio::test]
    async fn revised_synthesis_keeps_approved_inputs_and_reserves_a_new_file() {
        let (store, lease) = coordinator().await.unwrap();
        let root = &lease.task;
        sqlx::query("UPDATE tasks SET review_mode='user' WHERE task_id=?")
            .bind(&root.task_id)
            .execute(store.pool.as_ref())
            .await
            .unwrap();
        save(&store, root).await.unwrap();
        let inputs = store.team_snapshot(root).await.unwrap();
        store.report_team(&lease, &inputs, "Draft").await.unwrap();
        assert_eq!(
            store.get(&root.task_id).await.unwrap().unwrap().status,
            TaskStatus::InReview
        );
        let revised = store
            .review(&root.task_id, 1, None, Some("More detail"))
            .await
            .unwrap();
        assert!(store.pending_deliveries().await.unwrap().is_empty());
        let next = store
            .claim(&root.task_id, revised.revision)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            store.team_snapshot(&next.task).await.unwrap()[0].task_id,
            inputs[0].task_id
        );
        let path = "QA69/Final report v2.md";
        assert_eq!(
            store
                .handoff(&next.task)
                .await
                .unwrap()
                .unwrap()
                .delivery_path
                .as_deref(),
            Some(path)
        );
        let ctx = synthesis_context(&store, &next.task);
        assert!(reserve_delivery(&ctx, PATH).await.is_err());
        reserve_delivery(&ctx, path).await.unwrap();
    }

    #[tokio::test]
    async fn saved_receipt_requires_the_current_grant_and_revision() {
        let (store, lease) = coordinator().await.unwrap();
        let task = &lease.task;
        save(&store, task).await.unwrap();
        let path = PATH;
        let mut db = store.pool.acquire().await.unwrap();
        sqlx::query("UPDATE space_local_grants SET token_hash='replacement'")
            .execute(&mut *db)
            .await
            .unwrap();
        assert!(confirmed(&mut db, task, path).await.is_err());
        sqlx::query("UPDATE space_local_grants SET token_hash='grant'")
            .execute(&mut *db)
            .await
            .unwrap();
        sqlx::query("UPDATE space_local_entries SET modified_at='v2' WHERE local_id='new'")
            .execute(&mut *db)
            .await
            .unwrap();
        assert!(confirmed(&mut db, task, path).await.is_err());
    }

    #[tokio::test]
    async fn pending_save_pauses_until_manual_resume_without_replaying_workers() {
        for (state, expired) in [
            ("waiting_for_device", false),
            ("running", false),
            ("running", true),
        ] {
            let (store, lease) = coordinator().await.unwrap();
            let root = &lease.task.task_id;
            let inputs = store.team_snapshot(&lease.task).await.unwrap();
            sqlx::query("INSERT INTO space_local_jobs(id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,state,kind,actor,conversation,task_run_id)
                 VALUES('job',?,'save','write:body',?,0,'','grant',?,'create',?,?,?)")
                .bind(PERSONAL_SPACE_ID).bind(PATH).bind(state).bind(&lease.task.assignee_bot_id)
                .bind(&lease.task.execution_conversation_id).bind(&lease.task.run_id).execute(store.pool.as_ref()).await.unwrap();
            if expired {
                sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch() WHERE task_id=?")
                    .bind(root)
                    .execute(store.pool.as_ref())
                    .await
                    .unwrap();
                store.expire().await.unwrap();
            } else {
                store
                    .report_team(&lease, &inputs, "Still saving")
                    .await
                    .unwrap();
            }
            assert!(store.ready().await.unwrap().is_empty());
            assert!(store.pending_deliveries().await.unwrap().is_empty());
            let paused = store.get(root).await.unwrap().unwrap();
            assert_eq!(paused.status, TaskStatus::Waiting);
            assert_eq!(paused.waiting_reason.as_deref(), Some(UNCONFIRMED));
            let state: String =
                sqlx::query_scalar("SELECT state FROM space_local_jobs WHERE id='job'")
                    .fetch_one(store.pool.as_ref())
                    .await
                    .unwrap();
            assert_eq!(state, "invalidated");
            store.resume(root, 1).await.unwrap();
            let resumed = store.claim(root, 1).await.unwrap().unwrap();
            assert_ne!(resumed.task.run_id, lease.task.run_id);
            assert!(
                reserve_delivery(&synthesis_context(&store, &lease.task), PATH)
                    .await
                    .is_err()
            );
            reserve_delivery(&synthesis_context(&store, &resumed.task), PATH)
                .await
                .unwrap();
            save(&store, &resumed.task).await.unwrap();
            store.report_team(&resumed, &inputs, "Saved").await.unwrap();
            let outbox = store.pending_deliveries().await.unwrap();
            assert_eq!(outbox.len(), 1);
            assert!(crate::safety::link_check::links_personal_file(
                &outbox[0].text,
                PATH
            ));
        }
    }

    #[tokio::test]
    async fn missing_save_retries_only_the_coordinator_once_then_pauses() {
        let (store, lease) = coordinator().await.unwrap();
        let root = &lease.task.task_id;
        let inputs = store.team_snapshot(&lease.task).await.unwrap();
        let draft = format!(
            "[Claimed save]({})",
            space_file_link(PERSONAL_SPACE_ID, PATH)
        );
        store.report_team(&lease, &inputs, &draft).await.unwrap();
        let store = TaskStore::new(store.pool.clone());
        let waiting = store.get(root).await.unwrap().unwrap();
        assert_eq!(waiting.status, TaskStatus::Waiting);
        assert!(waiting.result.is_none());
        assert!(store.pending_deliveries().await.unwrap().is_empty());
        assert_eq!(
            store
                .handoff(&waiting)
                .await
                .unwrap()
                .unwrap()
                .repair_draft
                .as_deref(),
            Some(draft.as_str())
        );
        let ready = store.ready().await.unwrap();
        assert_eq!(ready.len(), 1);
        assert_eq!(&ready[0].task_id, root);
        let retry = store.claim(root, 1).await.unwrap().unwrap();
        store
            .report_team(&retry, &inputs, "Still unsaved")
            .await
            .unwrap();
        assert!(store.ready().await.unwrap().is_empty());
        let paused = store.get(root).await.unwrap().unwrap();
        assert_eq!(paused.status, TaskStatus::Waiting);
        assert!(paused.result.is_none());
        assert!(paused.waiting_reason.is_some());
        assert!(store.pending_deliveries().await.unwrap().is_empty());
        assert!(store.claim(root, 1).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn report_commits_the_same_link_once_to_board_and_outbox() {
        let url = space_file_link(PERSONAL_SPACE_ID, PATH);
        for text in ["Reviewed".to_owned(), format!("[Reviewed]({url})")] {
            let (store, lease) = coordinator().await.unwrap();
            let inputs = store.team_snapshot(&lease.task).await.unwrap();
            save(&store, &lease.task).await.unwrap();
            // Force a failure after the outbox INSERT. The same lease can retry.
            sqlx::query(
                "CREATE TRIGGER reject_done BEFORE UPDATE OF status ON tasks
                WHEN NEW.status='done' BEGIN SELECT RAISE(ABORT,'test failure'); END",
            )
            .execute(store.pool.as_ref())
            .await
            .unwrap();
            assert!(store.report_team(&lease, &inputs, &text).await.is_err());
            sqlx::query("DROP TRIGGER reject_done")
                .execute(store.pool.as_ref())
                .await
                .unwrap();
            let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM task_deliveries")
                .fetch_one(store.pool.as_ref())
                .await
                .unwrap();
            assert_eq!(queued, 0);
            assert_eq!(
                store
                    .get(&lease.task.task_id)
                    .await
                    .unwrap()
                    .unwrap()
                    .status,
                TaskStatus::InProgress
            );
            store.report_team(&lease, &inputs, &text).await.unwrap();
            assert!(store.report_team(&lease, &inputs, &text).await.is_err());
            let done = store.get(&lease.task.task_id).await.unwrap().unwrap();
            assert_eq!(done.status, TaskStatus::Done);
            let deliveries = store.pending_deliveries().await.unwrap();
            assert_eq!(deliveries.len(), 1);
            let body = &deliveries[0].text;
            assert_eq!(done.result.as_ref(), Some(body));
            assert!(body.contains(&text));
            assert_eq!(body.matches(&url).count(), 1);
            assert!(crate::safety::link_check::links_personal_file(body, PATH));
        }
    }
}
