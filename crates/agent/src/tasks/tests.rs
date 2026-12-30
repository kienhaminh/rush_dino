use super::*;

fn input(key: &str) -> NewTask {
    NewTask {
        origin: TaskOrigin {
            channel: "desktop".into(),
            account_id: None,
            conversation_id: "chat".into(),
            thread_id: None,
            source_message_id: "inbound".into(),
            requester_id: "operator".into(),
            reply_bot_id: "luna".into(),
        },
        objective_key: key.into(),
        goal: format!("Render {key}"),
        assignee_bot_id: "luna".into(),
        space_id: None,
        due_at: Some(10),
    }
}
async fn store() -> TaskStore {
    TaskStore::new(Arc::new(
        rushdino_common::test_db::memory_pool().await.unwrap(),
    ))
}
async fn claim(store: &TaskStore, task: &Task) -> TaskLease {
    store
        .claim(&task.task_id, task.revision)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn missing_titles_are_bounded_and_replay_legacy_rows() {
    let store = store().await;
    let mut task = input("summary");
    task.goal = format!("\n  Đọc\t{}\nDetails", "文".repeat(120));
    let saved = store.create_task(task.clone()).await.unwrap();
    assert_eq!(saved.title.unwrap(), format!("Đọc {}…", "文".repeat(95)));
    sqlx::query("UPDATE tasks SET title=NULL WHERE task_id=?")
        .bind(&saved.task_id)
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    assert_eq!(
        store.create_task(task).await.unwrap().task_id,
        saved.task_id
    );
}

#[tokio::test]
async fn revision_preserves_title_unless_renamed() {
    let store = store().await;
    let task = store
        .create_task_with_files(input("west"), media::Files::default(), Some("West"))
        .await
        .unwrap();
    let updated = store
        .revise(&task.task_id, task.revision, "Exclude next week")
        .await
        .unwrap();
    assert_eq!(updated.title.as_deref(), Some("West"));
    let renamed = store
        .revise_with_files(
            &task.task_id,
            updated.revision,
            "This week only",
            &[],
            media::Files::default(),
            Some("West weekly"),
        )
        .await
        .unwrap();
    assert_eq!(renamed.title.as_deref(), Some("West weekly"));
}

#[tokio::test]
async fn shared_message_is_deduplicated_and_only_one_worker_claims_each_goal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.db");
    let store = TaskStore::new(Arc::new(
        rushdino_common::test_db::file_pool(&path).await.unwrap(),
    ));
    let a = store.create_task(input("a")).await.unwrap();
    let b = store.create_task(input("b")).await.unwrap();
    assert_eq!(
        a.task_id,
        store.create_task(input("a")).await.unwrap().task_id
    );
    let mut other = input("a");
    other.origin.reply_bot_id = "nam".into();
    other.origin.account_id = Some("456".into());
    assert!(store.create_task(other).await.is_err());
    assert_eq!(store.list().await.unwrap().len(), 2);
    assert_ne!(a.execution_conversation_id, b.execution_conversation_id);
    let (first, second) =
        tokio::try_join!(store.claim(&a.task_id, 1), store.claim(&a.task_id, 1)).unwrap();
    assert_ne!(first.is_some(), second.is_some());
    let old = first.or(second).unwrap();
    let newer = store.reassign_task(&a.task_id, 1, "nam").await.unwrap();
    assert!(store.complete(&old, "late").await.is_err());
    store.complete(&claim(&store, &b).await, "B").await.unwrap();
    store
        .complete(&claim(&store, &newer).await, "A")
        .await
        .unwrap();
    let deliveries = store.pending_deliveries().await.unwrap();
    assert_eq!(deliveries.len(), 2);
    assert_eq!(deliveries[0].text, "B");
    assert!(deliveries[1].origin == a.origin);
    let key = &deliveries[0].delivery_id;
    assert!(store.claim_delivery(key).await.unwrap().is_some());
    assert!(store.claim_delivery(key).await.unwrap().is_none());
    store.pool.close().await;
    let reopened = TaskStore::new(Arc::new(
        rushdino_common::db::open_and_migrate(&path).await.unwrap(),
    ));
    reopened.recover().await.unwrap();
    reopened.recover().await.unwrap();
    assert_eq!(
        reopened
            .get(&b.task_id)
            .await
            .unwrap()
            .unwrap()
            .delivery_status,
        Some(DeliveryStatus::Unknown)
    );
    let remaining = reopened.pending_deliveries().await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].text, "A");
    reopened
        .claim_delivery(&remaining[0].delivery_id)
        .await
        .unwrap();
    reopened
        .finish_delivery(&remaining[0].delivery_id, DeliveryStatus::Blocked)
        .await
        .unwrap();
    assert_eq!(
        reopened.get(&a.task_id).await.unwrap().unwrap().status,
        TaskStatus::Done
    );
}

#[tokio::test]
async fn one_answer_cannot_resume_two_questions() {
    let store = store().await;
    let mut questions = Vec::new();
    for key in ["a", "b"] {
        let task = store.create_task(input(key)).await.unwrap();
        let waiting = store
            .wait_for_answer(&claim(&store, &task).await, "Continue?")
            .await
            .unwrap();
        questions.push(waiting.question_id.unwrap());
        assert!(store.resume(&task.task_id, task.revision).await.is_err());
    }
    let mut reply = input("a").origin;
    reply.source_message_id = "answer".into();
    let mut wrong = reply.clone();
    wrong.thread_id = Some("another-topic".into());
    assert!(store.answer(&wrong, &questions[0], "ok").await.is_err());
    let resumed = store.answer(&reply, &questions[0], "ok").await.unwrap();
    assert_eq!(resumed.answer.as_deref(), Some("ok"));
    assert!(store.answer(&reply, &questions[1], "ok").await.is_err());
    assert_eq!(store.ready().await.unwrap().len(), 1);
    assert_eq!(store.pending_deliveries().await.unwrap().len(), 1);
}

#[tokio::test]
async fn live_expiry_fences_late_writes_and_preserves_renewed_lease() {
    let store = store().await;
    let a = store.create_task(input("a")).await.unwrap();
    let b = store.create_task(input("b")).await.unwrap();
    let lost = claim(&store, &a).await;
    let live = claim(&store, &b).await;
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch() WHERE task_id=?")
        .bind(&a.task_id)
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    assert!(!store.renew(&lost).await.unwrap());
    assert!(store.worker_tasks(&lost).await.is_err());
    assert!(store.renew(&live).await.unwrap());
    assert!(store.complete(&lost, "late").await.is_err());
    store.expire().await.unwrap();
    assert_eq!(
        store.get(&a.task_id).await.unwrap().unwrap().status,
        TaskStatus::Waiting
    );
    store.resume(&a.task_id, 1).await.unwrap();
    let replacement = claim(&store, &a).await;
    assert!(store.complete(&lost, "late").await.is_err());
    store.complete(&replacement, "new").await.unwrap();
    assert!(store.wait_until(&live, 1).await.is_err());
    let when = chrono::Utc::now().timestamp() + 3600;
    store.wait_until(&live, when).await.unwrap();
    assert_eq!(store.next_wake().await.unwrap(), Some(when));
    sqlx::query("UPDATE tasks SET wake_at=unixepoch() WHERE task_id=?")
        .bind(&b.task_id)
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    store.expire().await.unwrap();
    assert_eq!(store.ready().await.unwrap()[0].task_id, b.task_id);
}

#[tokio::test]
async fn revised_parent_joins_only_selected_outputs_even_if_finishing_concurrently() {
    let store = store().await;
    let root = store.create_task(input("a")).await.unwrap();
    let parent = claim(&store, &root).await;
    let a = store
        .create_child(&parent, "a", "old", "nam")
        .await
        .unwrap();
    let b = store
        .create_child(&parent, "b", "keep", "luna")
        .await
        .unwrap();
    assert_eq!(a.title.as_deref(), Some("old"));
    let obsolete = claim(&store, &a).await;
    store
        .complete(&claim(&store, &b).await, "usable")
        .await
        .unwrap();
    store
        .wait_for(&parent, std::slice::from_ref(&a.task_id))
        .await
        .unwrap();
    let revised = store
        .revise_retaining(&root.task_id, 1, "new scope", &[b.task_id])
        .await
        .unwrap();
    assert!(store.complete(&obsolete, "late").await.is_err());
    let current = claim(&store, &revised).await;
    let fresh = store
        .create_child(&current, "a", "new", "nam")
        .await
        .unwrap();
    let child = claim(&store, &fresh).await;

    tokio::try_join!(
        store.wait_for(&current, std::slice::from_ref(&fresh.task_id)),
        store.complete(&child, "fresh")
    )
    .unwrap();
    assert!(store.complete(&child, "twice").await.is_err());
    assert_eq!(store.children(&root.task_id).await.unwrap().len(), 2);
    assert_eq!(store.ready().await.unwrap().len(), 1);
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    store
        .complete(&claim(&store, &revised).await, "combined")
        .await
        .unwrap();
    assert_eq!(store.pending_deliveries().await.unwrap().len(), 1);
}

#[tokio::test]
async fn cancellation_revokes_descendants_and_failed_outbox_rolls_back_completion() {
    let store = store().await;
    let root = store.create_task(input("a")).await.unwrap();
    let parent = claim(&store, &root).await;
    sqlx::query("CREATE TRIGGER fail_delivery BEFORE INSERT ON task_deliveries BEGIN SELECT RAISE(ABORT,'fault'); END").execute(store.pool.as_ref()).await.unwrap();
    assert!(store.complete(&parent, "ready").await.is_err());
    assert_eq!(
        store.get(&root.task_id).await.unwrap().unwrap().status,
        TaskStatus::InProgress
    );
    let a = store
        .create_child(&parent, "a", "draft", "nam")
        .await
        .unwrap();
    let b = store
        .create_child(&parent, "b", "draft", "nam")
        .await
        .unwrap();
    let live = claim(&store, &b).await;
    store.cancel(&a.task_id, 1).await.unwrap();
    assert_eq!(
        store
            .wait_for(&parent, std::slice::from_ref(&a.task_id))
            .await
            .unwrap()
            .status,
        TaskStatus::Waiting
    );
    store.cancel(&root.task_id, 1).await.unwrap();
    assert!(store.complete(&live, "late").await.is_err());
    assert!(store.ready().await.unwrap().is_empty());
}

#[tokio::test]
async fn tree_limit_applies_across_branches_and_allows_idempotent_replays() {
    let store = store().await;
    let root = store.create_task(input("a")).await.unwrap();
    let parent = claim(&store, &root).await;
    let mut first = None;
    for i in 0..32 {
        let child = store
            .create_child(&parent, &i.to_string(), "draft", "nam")
            .await
            .unwrap();
        first.get_or_insert(child);
    }
    let first = first.unwrap();
    assert_eq!(
        first.task_id,
        store
            .create_child(&parent, "0", "draft", "nam")
            .await
            .unwrap()
            .task_id
    );
    assert!(store
        .create_child(&claim(&store, &first).await, "extra", "draft", "luna")
        .await
        .is_err());
    store
        .wait_for(&parent, std::slice::from_ref(&first.task_id))
        .await
        .unwrap();
    store.cancel(&first.task_id, 1).await.unwrap();
    let blocked = store.get(&root.task_id).await.unwrap().unwrap();
    assert_eq!(blocked.status, TaskStatus::Waiting);
    assert!(blocked.waiting_reason.unwrap().contains("cancelled"));
}

#[tokio::test]
async fn scheduled_waits_have_a_durable_budget_per_revision() {
    let store = store().await;
    let task = store.create_task(input("timer")).await.unwrap();
    let when = chrono::Utc::now().timestamp() + 3600;
    for _ in 0..3 {
        let lease = claim(&store, &task).await;
        store.wait_until(&lease, when).await.unwrap();
        sqlx::query("UPDATE tasks SET wake_at=unixepoch() WHERE task_id=?")
            .bind(&task.task_id)
            .execute(store.pool.as_ref())
            .await
            .unwrap();
        store.recover().await.unwrap();
    }
    let lease = claim(&store, &task).await;
    assert_eq!(lease.task.scheduled_waits, 3);
    assert!(store.wait_until(&lease, when).await.is_err());
    assert!(store.ready().await.unwrap().is_empty());
    let revised = store
        .revise(&task.task_id, task.revision, "New request")
        .await
        .unwrap();
    assert_eq!(revised.scheduled_waits, 0);
    store
        .wait_until(&claim(&store, &revised).await, when)
        .await
        .unwrap();
}

#[tokio::test]
async fn child_completion_before_wait_releases_only_once_per_child_set() {
    let store = store().await;
    let root = store.create_task(input("root")).await.unwrap();
    let first = claim(&store, &root).await;
    let a = store
        .create_child(&first, "a", "draft", "nam")
        .await
        .unwrap();
    store
        .complete(&claim(&store, &a).await, "ready")
        .await
        .unwrap();
    assert_eq!(
        store
            .wait_for(&first, std::slice::from_ref(&a.task_id))
            .await
            .unwrap()
            .status,
        TaskStatus::Todo
    );
    let second = claim(&store, &root).await;
    assert!(store
        .wait_for(&second, std::slice::from_ref(&a.task_id))
        .await
        .is_err());
    assert!(store.ready().await.unwrap().is_empty());
    let b = store
        .create_child(&second, "b", "edit", "nam")
        .await
        .unwrap();
    assert_eq!(
        store
            .wait_for(&second, std::slice::from_ref(&b.task_id))
            .await
            .unwrap()
            .status,
        TaskStatus::Waiting
    );
    store
        .complete(&claim(&store, &b).await, "ready")
        .await
        .unwrap();
    let third = claim(&store, &root).await;
    assert!(store
        .wait_for(&third, std::slice::from_ref(&b.task_id))
        .await
        .is_err());
    store.complete(&third, "combined").await.unwrap();
}

async fn start_delegation(store: &TaskStore) -> Result<()> {
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at)
        VALUES('direct','assistant','running','chat','test','p','m','now','now')")
        .execute(store.pool.as_ref()).await?;
    Ok(())
}

async fn close_delegation(store: &TaskStore) -> Result<()> {
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id='direct'")
        .execute(store.pool.as_ref())
        .await?;
    Ok(())
}

async fn delegate(store: &TaskStore, key: &str) -> Result<Task> {
    let mut task = input(key);
    task.origin.channel = "desktop".into();
    task.origin.requester_id = "local".into();
    task.assignee_bot_id = "reviewer".into();
    store
        .delegate(
            task,
            Some("direct"),
            Some("Đồng ý"),
            Some("Kiểm tra và tổng hợp"),
            media::Files::default(),
            TaskSpec {
                delivery: Some("chat"),
                ..Default::default()
            },
        )
        .await
}

async fn assign_self(store: &TaskStore, key: &str) -> Result<Task> {
    let mut task = input(key);
    task.origin.channel = "desktop".into();
    task.origin.requester_id = "local".into();
    task.due_at = None;
    store
        .delegate(
            task,
            Some("direct"),
            Some("Đồng ý"),
            Some("Kiểm tra và tổng hợp"),
            media::Files::default(),
            TaskSpec {
                delivery: Some("chat"),
                ..Default::default()
            },
        )
        .await
}

#[tokio::test]
async fn sent_final_prevents_late_board_admission() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    sqlx::query("INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) VALUES(?, 'desktop','direct','progress','done','now')")
        .bind(crate::bot_messages::final_notification_id("direct")).execute(store.pool.as_ref()).await.unwrap();
    assert!(matches!(
        assign_self(&store, "a").await,
        Err(AppError::Conflict(_))
    ));
    assert!(!store.has_task_reply("direct").await.unwrap());
}

#[tokio::test]
async fn lone_self_assignment_waits_for_admission_and_replies_directly() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let first = assign_self(&store, "a").await.unwrap();
    assert_eq!(
        assign_self(&store, "a").await.unwrap().task_id,
        first.task_id
    );
    assert!(store.has_task_reply("direct").await.unwrap());
    assert!(first.parent_task_id.is_none());
    assert!(store.ready().await.unwrap().is_empty());
    assert!(store.claim(&first.task_id, 1).await.unwrap().is_none());
    close_delegation(&store).await.unwrap();
    assert_eq!(store.ready().await.unwrap().len(), 1);
    store
        .complete(&claim(&store, &first).await, "single")
        .await
        .unwrap();
    assert_eq!(store.pending_deliveries().await.unwrap()[0].text, "single");
}

#[tokio::test]
async fn self_and_peer_assignments_share_one_reply_in_either_order() {
    for (first_peer, second_peer) in [(false, false), (true, false), (false, true)] {
        let store = store().await;
        start_delegation(&store).await.unwrap();
        let first = if first_peer {
            delegate(&store, "a").await.unwrap()
        } else {
            assign_self(&store, "a").await.unwrap()
        };
        let second = if second_peer {
            delegate(&store, "b").await.unwrap()
        } else {
            assign_self(&store, "b").await.unwrap()
        };
        assert!(second.parent_task_id.is_some());
        assert!(store.has_task_reply("direct").await.unwrap());
        assert_eq!(store.ready().await.unwrap().len(), 2);
        let a = claim(&store, &first).await;
        let b = claim(&store, &second).await;
        assert_eq!(a.task.parent_task_id, b.task.parent_task_id);
        assert_ne!(
            a.task.execution_conversation_id,
            b.task.execution_conversation_id
        );
        store.complete(&b, "B").await.unwrap();
        store.complete(&a, "A").await.unwrap();
        assert!(store.pending_deliveries().await.unwrap().is_empty());
        assert!(store.ready().await.unwrap().is_empty());
        close_delegation(&store).await.unwrap();
        let root = store.ready().await.unwrap().remove(0);
        assert_eq!(
            media::task_tools(&store.pool, &root).await.unwrap(),
            &["tasks"]
        );
        let snapshot = store.team_snapshot(&root).await.unwrap();
        assert_eq!(snapshot.len(), 2);
        store
            .report_team(&claim(&store, &root).await, &snapshot, "joint")
            .await
            .unwrap();
        let replies = store.pending_deliveries().await.unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].text, "joint");
    }
}

#[tokio::test]
async fn coordinator_waits_for_closed_admission_and_all_peers_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("team.db");
    let store = TaskStore::new(Arc::new(
        rushdino_common::test_db::file_pool(&path).await.unwrap(),
    ));
    start_delegation(&store).await.unwrap();
    let first = delegate(&store, "a").await.unwrap();
    assert_eq!(first.title.as_deref(), Some("Render a"));
    let mut conflicting = input("a");
    conflicting.origin = first.origin.clone();
    assert!(store.create_task(conflicting).await.is_err());
    store
        .complete(&claim(&store, &first).await, "a-result")
        .await
        .unwrap();
    assert!(store.ready().await.unwrap().is_empty());
    let second = delegate(&store, "b").await.unwrap();
    assert_eq!(first.parent_task_id, second.parent_task_id);
    assert_eq!(first.task_id, delegate(&store, "a").await.unwrap().task_id);
    close_delegation(&store).await.unwrap();
    assert!(delegate(&store, "late").await.is_err());
    assert_eq!(store.ready().await.unwrap().len(), 1);
    store
        .complete(&claim(&store, &second).await, "b-result")
        .await
        .unwrap();
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    store.pool.close().await;
    let reopened = TaskStore::new(Arc::new(
        rushdino_common::db::open_and_migrate(&path).await.unwrap(),
    ));
    reopened.recover().await.unwrap();
    let ready = reopened.ready().await.unwrap();
    assert_eq!(ready.len(), 1);
    let root = &ready[0];
    assert_eq!(root.assignee_bot_id, "luna");
    let handoff = reopened.handoff(root).await.unwrap().unwrap();
    assert_eq!(handoff.operator_message.as_deref(), Some("Đồng ý"));
    assert!(reopened.handoff(&first).await.unwrap().is_none());
    assert_eq!(root.goal, "Kiểm tra và tổng hợp");
    assert_eq!(root.title.as_deref(), Some("Kiểm tra và tổng hợp"));
    let expired = claim(&reopened, root).await;
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch() WHERE task_id=?")
        .bind(&root.task_id)
        .execute(reopened.pool.as_ref())
        .await
        .unwrap();
    reopened.recover().await.unwrap();
    assert_eq!(reopened.ready().await.unwrap().len(), 1);
    let run = claim(&reopened, root).await;
    let snapshot = reopened.team_snapshot(root).await.unwrap();
    assert!(reopened
        .report_team(&expired, &snapshot, "late")
        .await
        .is_err());
    assert_eq!(snapshot.len(), 2);
    reopened
        .report_team(&run, &snapshot, "combined")
        .await
        .unwrap();
    assert!(reopened
        .report_team(&run, &snapshot, "duplicate")
        .await
        .is_err());
    assert!(reopened.ready().await.unwrap().is_empty());
    let outbox = reopened.pending_deliveries().await.unwrap();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].task_id, root.task_id);
    assert_eq!(outbox[0].text, "combined");
    assert!(outbox[0].origin == first.origin);
}

#[tokio::test]
async fn coordinator_addresses_one_blocker_and_fences_stale_updates() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let a = delegate(&store, "a").await.unwrap();
    let b = delegate(&store, "b").await.unwrap();
    close_delegation(&store).await.unwrap();
    store
        .pause(&claim(&store, &a).await, "check media")
        .await
        .unwrap();
    let asked = store
        .wait_for_answer(&claim(&store, &b).await, "raw question")
        .await
        .unwrap();
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    let root = store.ready().await.unwrap().remove(0);
    let run = claim(&store, &root).await;
    let snapshot = store.team_snapshot(&root).await.unwrap();
    assert_eq!(snapshot[0].task_id, b.task_id);
    assert!(store.attention(None).await.unwrap().is_empty());
    assert!(store
        .board(None)
        .await
        .unwrap()
        .iter()
        .all(|task| task.question_id.is_none()));
    assert!(store
        .answer(
            &asked.origin,
            asked.question_id.as_deref().unwrap(),
            "early"
        )
        .await
        .is_err());
    store
        .report_team(&run, &snapshot, "Reviewed question")
        .await
        .unwrap();
    let outbox = store.pending_deliveries().await.unwrap();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].text, "Reviewed question");
    assert_eq!(
        store.attention(None).await.unwrap()[0]
            .waiting_reason
            .as_deref(),
        Some("Reviewed question")
    );
    assert_eq!(outbox[0].question_id, asked.question_id);
    store.recover().await.unwrap();
    assert!(store.ready().await.unwrap().is_empty());
    let mut reply = asked.origin.clone();
    reply.source_message_id = "reply".into();
    let answered = store
        .answer(&reply, asked.question_id.as_deref().unwrap(), "blue")
        .await
        .unwrap();
    assert_eq!(answered.task_id, b.task_id);
    let worker_question: String =
        sqlx::query_scalar("SELECT question FROM task_answers WHERE task_id=?")
            .bind(&b.task_id)
            .fetch_one(store.pool.as_ref())
            .await
            .unwrap();
    assert_eq!(worker_question, "raw question");
    assert_eq!(answered.goal, b.goal);
    assert_eq!(
        store.decisions(&answered).await.unwrap(),
        [("raw question".into(), "blue".into())]
    );
    assert_eq!(
        store.decisions(&root).await.unwrap(),
        [("Reviewed question".into(), "blue".into())]
    );
    assert!(store.decisions(&a).await.unwrap().is_empty());
    store
        .complete(&claim(&store, &answered).await, "blue result")
        .await
        .unwrap();
    assert_eq!(store.ready().await.unwrap().len(), 1);
    let run = claim(&store, &root).await;
    let snapshot = store.team_snapshot(&root).await.unwrap();
    let edited = store
        .revise(&a.task_id, a.revision, "check different file")
        .await
        .unwrap();
    store
        .report_team(&run, &snapshot, "superseded")
        .await
        .unwrap();
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    store
        .pause(&claim(&store, &edited).await, "still missing")
        .await
        .unwrap();
    assert_eq!(store.ready().await.unwrap().len(), 1);
    let run = claim(&store, &root).await;
    let snapshot = store.team_snapshot(&root).await.unwrap();
    store
        .report_team(&run, &snapshot, "Which file?")
        .await
        .unwrap();
    assert!(store.ready().await.unwrap().is_empty());
    let pending = store.pending_deliveries().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].task_id, edited.task_id);
    assert!(pending[0].question_id.is_some());
    store
        .resume(&edited.task_id, edited.revision)
        .await
        .unwrap();
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    store
        .complete(&claim(&store, &edited).await, "checked")
        .await
        .unwrap();
    assert_eq!(store.ready().await.unwrap()[0].task_id, root.task_id);
}

#[tokio::test]
async fn coordinator_keeps_cancelled_dependency_visible_after_stale_report_or_expiry() {
    for expired in [false, true] {
        let store = store().await;
        start_delegation(&store).await.unwrap();
        let worker = delegate(&store, "review").await.unwrap();
        close_delegation(&store).await.unwrap();
        store
            .pause(&claim(&store, &worker).await, "missing file")
            .await
            .unwrap();
        let root = store.ready().await.unwrap().remove(0);
        let lease = claim(&store, &root).await;
        let seen = store.team_snapshot(&root).await.unwrap();
        store
            .cancel(&worker.task_id, worker.revision)
            .await
            .unwrap();
        if expired {
            sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch() WHERE task_id=?")
                .bind(&root.task_id)
                .execute(store.pool.as_ref())
                .await
                .unwrap();
            store.recover().await.unwrap();
        } else {
            store
                .report_team(&lease, &seen, "stale question")
                .await
                .unwrap();
        }
        let held = store.get(&root.task_id).await.unwrap().unwrap();
        assert_eq!(held.status, TaskStatus::Waiting);
        assert!(held.waiting_reason.unwrap().contains("cancelled"));
        assert!(held.question_id.is_none());
        assert!(store.pending_deliveries().await.unwrap().is_empty());
        assert!(store.ready().await.unwrap().is_empty());
        assert!(store.resume(&root.task_id, root.revision).await.is_err());
        let revised = store
            .revise(&root.task_id, root.revision, "revised scope")
            .await
            .unwrap();
        assert_eq!(store.ready().await.unwrap()[0].task_id, revised.task_id);
    }
}

#[test]
fn operator_and_worker_task_actions_share_only_list() {
    use crate::{
        engine::context::tools::narrow_schema, runtime_context::RunTrigger, tool_catalog::TASKS,
        tool_contract::ToolContext,
    };
    use rushdino_providers::types::ToolDefinition;
    use serde_json::json;

    let mut operator = ToolDefinition {
        name: TASKS.name.into(),
        description: TASKS.description.into(),
        parameters: crate::tool_catalog::parameters::<crate::tools::tasks::TasksTool>(),
    };
    let mut worker = operator.clone();
    narrow_schema(&mut operator, &ToolContext::default(), false, false);
    narrow_schema(
        &mut worker,
        &ToolContext {
            trigger: RunTrigger::Task,
            ..Default::default()
        },
        false,
        false,
    );
    assert_eq!(
        operator.parameters["properties"]["action"]["enum"],
        json!([
            "create",
            "activate",
            "mark_done",
            "list",
            "cancel",
            "revise",
            "reassign",
            "resume"
        ])
    );
    assert_eq!(
        worker.parameters["properties"]["action"]["enum"],
        json!([
            "list",
            "child",
            "ask",
            "wait_until",
            "wait_for",
            "pause",
            "read_result"
        ])
    );
}

#[tokio::test]
async fn worker_list_is_bound_to_its_active_lease_and_current_direct_children() {
    use crate::{
        agent_manager::{default_main_template, AgentManager, AgentTemplate},
        caller::TurnAuthority,
        tool_contract::{ToolContext, TypedTool},
        tools::tasks::TasksTool,
    };
    use serde_json::{from_value, json};

    let store = store().await;
    let dir = tempfile::tempdir().unwrap();
    let bots = Arc::new(AgentManager::new(dir.path().into()));
    bots.save_bot(&AgentTemplate {
        id: "reader".into(),
        ..default_main_template()
    })
    .await
    .unwrap();
    let reader = bots.resolve("reader").unwrap();
    let tool = TasksTool {
        pool: store.pool.clone(),
        bots,
    };
    start_delegation(&store).await.unwrap();
    let worker = delegate(&store, "review").await.unwrap();
    let sibling = delegate(&store, "unrelated").await.unwrap();
    close_delegation(&store).await.unwrap();
    let previous = claim(&store, &worker).await;
    store
        .create_child(&previous, "1", "obsolete", &reader)
        .await
        .unwrap();
    let revised = store
        .revise(&worker.task_id, worker.revision, "new scope")
        .await
        .unwrap();
    let lease = claim(&store, &revised).await;
    let mut ctx = ToolContext {
        actor_id: revised.assignee_bot_id.clone(),
        trigger: crate::runtime_context::RunTrigger::Task,
        run_id: lease.task.run_id.clone(),
        conversation_id: Some(revised.execution_conversation_id.clone()),
        turn: TurnAuthority::Background,
        ..Default::default()
    };
    let list = || from_value(json!({"action":"list"})).unwrap();
    let rows = tool.call(&ctx, list()).await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["task_id"], revised.task_id);
    let assignment = from_value(json!({
        "action":"child", "objective_key":"1", "text":"verify", "bot_id":reader
    }))
    .unwrap();
    let assigned = tool.call(&ctx, assignment).await.unwrap();
    assert_eq!(assigned["bot_id"], reader);
    let child = store.children(&revised.task_id).await.unwrap().remove(0);
    let child_lease = claim(&store, &child).await;
    store
        .create_child(&child_lease, "1", "private", &reader)
        .await
        .unwrap();
    let rows = tool.call(&ctx, list()).await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["task_id"], revised.task_id);
    assert_eq!(rows[1]["task_id"], child.task_id);
    assert_eq!(rows[1]["status"], "in_progress");
    assert!(!rows.to_string().contains(&child_lease.lease_token));
    let cancel = from_value(json!({
        "action":"cancel", "task_id":child.task_id, "revision":child.revision
    }))
    .unwrap();
    assert!(tool.call(&ctx, cancel).await.is_err());
    ctx.conversation_id = Some(sibling.execution_conversation_id);
    assert!(tool.call(&ctx, list()).await.is_err());
    ctx.conversation_id = Some(revised.execution_conversation_id);
    track_run(&store, &lease, true).await.unwrap();
    assert!(!store.renew(&lease).await.unwrap());
    assert!(tool.call(&ctx, list()).await.is_err());
    store.pause(&lease, "stopped").await.unwrap();
    assert!(tool.call(&ctx, list()).await.is_err());
}

#[tokio::test]
async fn group_worker_and_child_assignee_must_still_be_members() {
    let store = store().await;
    sqlx::raw_sql(
        "INSERT INTO group_chats(id,title,lead,created_at,updated_at)
         VALUES('chat','Review','luna','now','now');
         INSERT INTO group_members(group_id,bot_id) VALUES('chat','luna'),('chat','reader');",
    )
    .execute(store.pool.as_ref())
    .await
    .unwrap();
    let mut task = input("review");
    task.origin.channel = "group".into();
    let root = store.create_task(task).await.unwrap();
    let lease = claim(&store, &root).await;
    store
        .create_child(&lease, "1", "inspect", "reader")
        .await
        .unwrap();
    assert_eq!(store.worker_tasks(&lease).await.unwrap().len(), 2);
    assert!(store
        .create_child(&lease, "2", "check", "outsider")
        .await
        .is_err());
    let child = store.children(&root.task_id).await.unwrap().remove(0);
    store
        .complete(&claim(&store, &child).await, "review")
        .await
        .unwrap();
    assert!(store
        .result_page(&lease, &child.task_id, child.revision, 0)
        .await
        .is_ok());
    assert!(!store
        .visible_tasks(&root.origin, None, 0)
        .await
        .unwrap()
        .is_empty());
    assert!(store.renew(&lease).await.unwrap());
    sqlx::query("DELETE FROM group_members WHERE group_id='chat' AND bot_id='luna'")
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    assert!(store
        .result_page(&lease, &child.task_id, child.revision, 0)
        .await
        .is_err());
    assert!(store.worker_tasks(&lease).await.is_err());
    assert!(store.visible_tasks(&root.origin, None, 0).await.is_err());
    assert!(!store.renew(&lease).await.unwrap());
    assert!(store
        .create_child(&lease, "3", "check", "reader")
        .await
        .is_err());
    assert_eq!(store.children(&root.task_id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn nested_assignments_stop_at_depth_eight() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let mut worker = delegate(&store, "review").await.unwrap();
    close_delegation(&store).await.unwrap();
    for _ in 2..=8 {
        let lease = claim(&store, &worker).await;
        worker = store
            .create_child(&lease, "1", "inspect", "reader")
            .await
            .unwrap();
    }
    let lease = claim(&store, &worker).await;
    assert!(matches!(
        store.create_child(&lease, "1", "inspect", "reader").await,
        Err(AppError::Conflict(_))
    ));
}

#[tokio::test]
async fn nested_worker_returns_a_technical_gap_to_its_parent_without_a_question() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let worker = delegate(&store, "review").await.unwrap();
    close_delegation(&store).await.unwrap();
    let lease = claim(&store, &worker).await;
    let child = store
        .create_child(&lease, "1", "inspect", "reader")
        .await
        .unwrap();
    store
        .wait_for(&lease, std::slice::from_ref(&child.task_id))
        .await
        .unwrap();
    let gap = "Checked the outline. Could not inspect the attachment.";
    store
        .complete(&claim(&store, &child).await, gap)
        .await
        .unwrap();
    let ready = store.ready().await.unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].task_id, worker.task_id);
    let children = store.children(&worker.task_id).await.unwrap();
    assert_eq!(children[0].result.as_deref(), Some(gap));
    assert!(store.attention(None).await.unwrap().is_empty());
    assert!(store.pending_deliveries().await.unwrap().is_empty());
}

#[tokio::test]
async fn nested_cancelled_dependency_needs_revision_instead_of_an_answer() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let worker = delegate(&store, "review").await.unwrap();
    close_delegation(&store).await.unwrap();
    let lease = claim(&store, &worker).await;
    let child = store
        .create_child(&lease, "check", "verify", "reader")
        .await
        .unwrap();
    store
        .wait_for(&lease, std::slice::from_ref(&child.task_id))
        .await
        .unwrap();
    store.cancel(&child.task_id, child.revision).await.unwrap();
    let held = store.get(&worker.task_id).await.unwrap().unwrap();
    assert!(held.waiting_reason.unwrap().contains("cancelled"));
    assert!(held.question_id.is_none());
    assert!(store
        .resume(&worker.task_id, worker.revision)
        .await
        .is_err());
    assert!(store.ready().await.unwrap().is_empty());
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    let revised = store
        .revise(&worker.task_id, worker.revision, "independent review")
        .await
        .unwrap();
    store
        .complete(&claim(&store, &revised).await, "reviewed")
        .await
        .unwrap();
    assert_eq!(
        store.ready().await.unwrap()[0].task_id,
        worker.parent_task_id.unwrap()
    );
}

async fn track_run(store: &TaskStore, lease: &TaskLease, abort: bool) -> Result<()> {
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at,abort_requested)
        VALUES(?,'assistant','running',?,'test','p','m','now','now',?)")
        .bind(&lease.task.run_id).bind(&lease.task.execution_conversation_id).bind(abort)
        .execute(store.pool.as_ref()).await?;
    Ok(())
}

#[tokio::test]
async fn aborted_run_cannot_publish_but_can_pause_and_recover() {
    let store = store().await;
    let task = store.create_task(input("a")).await.unwrap();
    let lease = claim(&store, &task).await;
    track_run(&store, &lease, true).await.unwrap();
    assert!(store.complete(&lease, "discarded").await.is_err());
    assert!(store
        .wait_for_answer(&lease, "discarded question")
        .await
        .is_err());
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    store.pause(&lease, "stopped").await.unwrap();
    store.resume(&task.task_id, task.revision).await.unwrap();
    let replacement = claim(&store, &task).await;
    track_run(&store, &replacement, false).await.unwrap();
    store.complete(&replacement, "published").await.unwrap();
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id=?")
        .bind(&replacement.task.run_id)
        .fetch_one(store.pool.as_ref())
        .await
        .unwrap();
    assert_eq!(state, "completed");
    assert_eq!(
        store.pending_deliveries().await.unwrap()[0].text,
        "published"
    );
}

#[tokio::test]
async fn coordinator_checks_its_own_abort_and_ignores_the_originating_turn_abort() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let child = delegate(&store, "a").await.unwrap();
    sqlx::query("UPDATE runtime_runs SET state='aborted',abort_requested=1 WHERE id='direct'")
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    let worker = claim(&store, &child).await;
    track_run(&store, &worker, false).await.unwrap();
    store.complete(&worker, "review").await.unwrap();
    let root = store.ready().await.unwrap().remove(0);
    let lease = claim(&store, &root).await;
    let seen = store.team_snapshot(&root).await.unwrap();
    track_run(&store, &lease, true).await.unwrap();
    assert!(store.report_team(&lease, &seen, "discarded").await.is_err());
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    sqlx::query("UPDATE tasks SET lease_expires_at=unixepoch() WHERE task_id=?")
        .bind(&root.task_id)
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    store.recover().await.unwrap();
    assert!(store.ready().await.unwrap().is_empty());
    store.resume(&root.task_id, root.revision).await.unwrap();
}

#[tokio::test]
async fn result_pages_follow_the_direct_parent_revision_and_lease() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let child = delegate(&store, "report").await.unwrap();
    let sibling = delegate(&store, "other").await.unwrap();
    close_delegation(&store).await.unwrap();
    let work = claim(&store, &child).await;
    let other = claim(&store, &sibling).await;
    let text = format!("{}🦖\0đ", "ế".repeat(3000));
    store.complete(&work, &text).await.unwrap();
    assert!(store
        .result_page(&other, &child.task_id, child.revision, 0)
        .await
        .is_err());
    store.complete(&other, "ok").await.unwrap();
    let root = store.ready().await.unwrap().remove(0);
    let owner = claim(&store, &root).await;
    let page = |rev, offset| store.result_page(&owner, &child.task_id, rev, offset);
    let first = page(child.revision, 0).await.unwrap();
    assert_eq!(first["next_offset"], 3000);
    let last = page(child.revision, 3000).await.unwrap();
    assert_eq!(last["result"], "🦖\0đ");
    assert!(last["next_offset"].is_null());
    assert!(page(child.revision + 1, 0).await.is_err());
    assert!(page(child.revision, -1).await.is_err());
    assert!(page(child.revision, 3004).await.is_err());
    track_run(&store, &owner, true).await.unwrap();
    assert!(page(child.revision, 0).await.is_err());
}

async fn dependent(store: &TaskStore, key: &str, ids: &[String]) -> Task {
    store
        .create_task_with_files(
            input(key),
            media::Files::default(),
            TaskSpec {
                depends_on: ids,
                acceptance: Some("Include verified figures"),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn diamond_releases_only_its_consumers_after_both_signals() {
    let store = store().await;
    let a = store.create_task(input("a")).await.unwrap();
    let b = dependent(&store, "b", std::slice::from_ref(&a.task_id)).await;
    let c = dependent(&store, "c", std::slice::from_ref(&a.task_id)).await;
    let d = dependent(&store, "d", &[b.task_id.clone(), c.task_id.clone()]).await;
    assert_eq!(d.status, TaskStatus::Waiting);
    assert!(store.claim(&d.task_id, 1).await.unwrap().is_none());
    assert_eq!(store.ready().await.unwrap().len(), 1);
    store
        .complete(&claim(&store, &a).await, "base")
        .await
        .unwrap();
    assert_eq!(store.ready().await.unwrap().len(), 2);
    let left = claim(&store, &b).await;
    let right = claim(&store, &c).await;
    tokio::try_join!(
        store.complete(&left, "left"),
        store.complete(&right, "right")
    )
    .unwrap();
    store.recover().await.unwrap();
    let (one, two) =
        tokio::try_join!(store.claim(&d.task_id, 1), store.claim(&d.task_id, 1)).unwrap();
    assert_ne!(one.is_some(), two.is_some());
    let leased = one.or(two).unwrap();
    assert_eq!(store.inputs(&leased.task).await.unwrap().len(), 2);
    assert_eq!(
        store.result_page(&leased, &b.task_id, 1, 0).await.unwrap()["result"],
        "left"
    );
    // A transitive prerequisite was assigned to B and C only. D may read
    // their reports, never the original input merely because it is upstream.
    assert!(store.result_page(&leased, &a.task_id, 1, 0).await.is_err());
    assert_eq!(
        leased.task.acceptance.as_deref(),
        Some("Include verified figures")
    );
    assert!(store.ready().await.unwrap().is_empty());
}

#[tokio::test]
async fn graph_rejects_cycles_and_cross_request_edges_without_consuming_lease() {
    let store = store().await;
    let a = store.create_task(input("a")).await.unwrap();
    let b = dependent(&store, "b", std::slice::from_ref(&a.task_id)).await;
    let c = dependent(&store, "c", std::slice::from_ref(&b.task_id)).await;
    let mut outside = input("other");
    outside.origin.source_message_id = "elsewhere".into();
    let other = store.create_task(outside).await.unwrap();
    let lease = claim(&store, &a).await;
    for id in [&a.task_id, &c.task_id, &other.task_id] {
        assert!(store
            .wait_for(&lease, std::slice::from_ref(id))
            .await
            .is_err());
    }
    assert!(store.inputs(&a).await.unwrap().is_empty());
    store.complete(&lease, "done").await.unwrap();
    store.cancel(&b.task_id, 1).await.unwrap();
    let blocked = store.get(&c.task_id).await.unwrap().unwrap();
    assert!(blocked.blocked && blocked.waiting_reason.unwrap().contains("cancelled"));
    assert!(store.claim(&c.task_id, 1).await.unwrap().is_none());
    let revised = store.revise(&c.task_id, 1, "Independent").await.unwrap();
    assert!(revised.depends_on.is_empty());
    let goals: Vec<String> =
        sqlx::query_scalar("SELECT goal FROM task_briefs WHERE task_id=? ORDER BY revision")
            .bind(&c.task_id)
            .fetch_all(store.pool.as_ref())
            .await
            .unwrap();
    assert_eq!(goals, ["Render c", "Independent"]);
}

#[tokio::test]
async fn optional_input_and_group_membership_do_not_impose_waits() {
    let store = store().await;
    let a = store.create_task(input("a")).await.unwrap();
    let b = store
        .create_task_with_files(
            input("b"),
            media::Files::default(),
            TaskSpec {
                reference_ids: std::slice::from_ref(&a.task_id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store.cancel(&a.task_id, 1).await.unwrap();
    let lease = claim(&store, &b).await;
    let child = store
        .create_child(&lease, "child", "independent", "luna")
        .await
        .unwrap();
    store.complete(&lease, "done").await.unwrap();
    store
        .complete(&claim(&store, &child).await, "available")
        .await
        .unwrap();
}

#[tokio::test]
async fn cancelling_one_consumer_keeps_the_shared_producer_live() {
    let store = store().await;
    let root = store.create_task(input("first")).await.unwrap();
    let parent = claim(&store, &root).await;
    let producer = store
        .create_child(&parent, "shared", "figures", "luna")
        .await
        .unwrap();
    let shared = std::slice::from_ref(&producer.task_id);
    let second = dependent(&store, "second", shared).await;
    store.wait_for(&parent, shared).await.unwrap();
    let work = claim(&store, &producer).await;
    store.cancel(&root.task_id, 1).await.unwrap();
    store.complete(&work, "verified").await.unwrap();
    let ready = store.ready().await.unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].task_id, second.task_id);
}

#[tokio::test]
async fn board_keeps_saved_evidence_without_exposing_an_unavailable_file_link() {
    let store = store().await;
    let task = store.create_task(input("draft")).await.unwrap();
    sqlx::query("INSERT INTO task_artifact_results(task_id,revision,path,region,local_id,modified_at,operation_id)
        VALUES(?,1,'outline.md','intro','private-id','when','private-operation')")
        .bind(&task.task_id).execute(store.pool.as_ref()).await.unwrap();
    let board = store.board(None).await.unwrap();
    let output = &board[0].outputs.0[0];
    assert_eq!(output.path, "outline.md");
    assert_eq!(output.region, "intro");
    assert_eq!(output.saved, "when");
    assert!(output.current.is_none() && output.space_id.is_none());
    assert!(!serde_json::to_string(&board).unwrap().contains("private-"));
}

#[tokio::test]
async fn cancelled_sibling_does_not_hide_a_targeted_question() {
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let cancelled = delegate(&store, "cancelled").await.unwrap();
    let active = delegate(&store, "active").await.unwrap();
    close_delegation(&store).await.unwrap();
    store.cancel(&cancelled.task_id, 1).await.unwrap();
    let asked = store
        .wait_for_answer(&claim(&store, &active).await, "Which date?")
        .await
        .unwrap();
    let root = store.ready().await.unwrap().remove(0);
    let snapshot = store.team_snapshot(&root).await.unwrap();
    assert_eq!(snapshot[0].task_id, active.task_id);
    store
        .report_team(&claim(&store, &root).await, &snapshot, "Which date?")
        .await
        .unwrap();
    assert_eq!(store.attention(None).await.unwrap().len(), 1);
    assert!(store.ready().await.unwrap().is_empty());
    let mut origin = asked.origin;
    origin.source_message_id = "date-reply".into();
    let resumed = store
        .answer(&origin, asked.question_id.as_deref().unwrap(), "Friday")
        .await
        .unwrap();
    assert_eq!(resumed.task_id, active.task_id);
    store
        .complete(&claim(&store, &resumed).await, "Friday")
        .await
        .unwrap();
    assert!(store.ready().await.unwrap().is_empty());
    assert!(store.get(&root.task_id).await.unwrap().unwrap().blocked);
}

#[tokio::test]
async fn revision_retains_a_live_dependency_and_its_upstream_lease() {
    let store = store().await;
    let root = store.create_task(input("root")).await.unwrap();
    let parent = claim(&store, &root).await;
    let source = store
        .create_child(&parent, "source", "figures", "luna")
        .await
        .unwrap();
    let work = claim(&store, &source).await;
    let child = store
        .create_child_with_files(
            &parent,
            "check",
            "verify",
            "luna",
            &[],
            TaskSpec {
                depends_on: std::slice::from_ref(&source.task_id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let revised = store
        .revise_with_files(
            &root.task_id,
            1,
            "New summary",
            &[],
            media::Files::default(),
            TaskSpec {
                depends_on: std::slice::from_ref(&child.task_id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(revised.status, TaskStatus::Waiting);
    assert!(!revised.blocked);
    store.complete(&work, "source").await.unwrap();
    store
        .complete(&claim(&store, &child).await, "verified")
        .await
        .unwrap();
    let ready = store.ready().await.unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].task_id, root.task_id);
    assert_eq!(ready[0].revision, 2);
}

async fn draft_fixture() -> (TaskStore, TaskLease, Task) {
    use crate::safety::link_check::PERSONAL_SPACE_ID;
    let store = store().await;
    start_delegation(&store).await.unwrap();
    let child = delegate(&store, "review").await.unwrap();
    let root = store
        .get(child.parent_task_id.as_ref().unwrap())
        .await
        .unwrap()
        .unwrap();
    let pool = store.pool.as_ref();
    sqlx::query("INSERT INTO spaces(id,name,path) VALUES(?,'My Space','')")
        .bind(PERSONAL_SPACE_ID)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES(?,'grant')")
        .bind(PERSONAL_SPACE_ID)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO space_local_entries(space_id,local_id,path,kind,modified_at)
        VALUES(?,'file','draft.txt','text','v1')",
    )
    .bind(PERSONAL_SPACE_ID)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO space_local_jobs(id,space_id,operation_id,local_id,path,size,modified_at,
        grant_hash,state,result,kind,actor,conversation,origin_run_id,edit_file_id)
        VALUES('receipt',?,'save','write:1','draft.txt',40,'v1','grant','completed','draft.txt',
        'create','luna','chat','direct','file')",
    )
    .bind(PERSONAL_SPACE_ID)
    .execute(pool)
    .await
    .unwrap();
    close_delegation(&store).await.unwrap();
    store
        .complete(&claim(&store, &child).await, "reviewed")
        .await
        .unwrap();
    store.ready().await.unwrap();
    let lease = claim(&store, &root).await;
    (store, lease, child)
}

#[tokio::test]
async fn only_coordinator_sees_current_drafts_from_the_exact_source_turn() {
    use crate::safety::link_check::{space_file_link, PERSONAL_SPACE_ID};
    let (store, lease, child) = draft_fixture().await;
    let root = lease.task;
    let pool = store.pool.as_ref();
    let drafts = artifacts::context(pool, &root, &[]).await.unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0]["source_draft"], true);
    assert_eq!(drafts[0]["editable"], false);
    assert_eq!(
        drafts[0]["link"],
        space_file_link(PERSONAL_SPACE_ID, "draft.txt")
    );
    assert!(artifacts::context(pool, &child, &[])
        .await
        .unwrap()
        .is_empty());
    for change in [
        "origin_run_id='different'",
        "actor='other'",
        "conversation='elsewhere'",
        "state='waiting_for_device'",
        "grant_hash='expired'",
        "edit_file_id='replaced'",
        "modified_at='old'",
        "result='elsewhere.txt'",
        "local_id='edit:1'",
    ] {
        sqlx::query(&format!(
            "UPDATE space_local_jobs SET {change} WHERE id='receipt'"
        ))
        .execute(pool)
        .await
        .unwrap();
        assert!(
            artifacts::context(pool, &root, &[])
                .await
                .unwrap()
                .is_empty(),
            "{change}"
        );
        sqlx::query("UPDATE space_local_jobs SET origin_run_id='direct', actor='luna',conversation='chat',
            state='completed',grant_hash='grant',edit_file_id='file',modified_at='v1',result='draft.txt',local_id='write:1'
            WHERE id='receipt'").execute(pool).await.unwrap();
    }
}

#[tokio::test]
async fn draft_receipts_are_rechecked_at_synthesis_and_delivery() {
    for change in [
        "UPDATE space_local_entries SET modified_at='v2'",
        "UPDATE space_local_entries SET local_id='replacement'",
        "DELETE FROM space_local_entries",
        "DELETE FROM space_local_grants",
        "DELETE FROM space_local_jobs",
        "",
    ] {
        let (store, lease, _) = draft_fixture().await;
        let inputs = store.team_snapshot(&lease.task).await.unwrap();
        let pool = store.pool.as_ref();
        assert_eq!(
            artifacts::context(pool, &lease.task, &inputs)
                .await
                .unwrap()
                .len(),
            1
        );
        if !change.is_empty() {
            sqlx::query(change).execute(pool).await.unwrap();
            assert!(
                store.report_team(&lease, &inputs, "draft").await.is_err(),
                "{change}"
            );
            assert!(store.pending_deliveries().await.unwrap().is_empty());
        }
        let (store, lease, _) = draft_fixture().await;
        let inputs = store.team_snapshot(&lease.task).await.unwrap();
        let pool = store.pool.as_ref();
        artifacts::context(pool, &lease.task, &inputs)
            .await
            .unwrap();
        store.report_team(&lease, &inputs, "draft").await.unwrap();
        let delivery = store.pending_deliveries().await.unwrap().remove(0);
        if !change.is_empty() {
            sqlx::query(change).execute(pool).await.unwrap();
        }
        assert_eq!(
            store
                .claim_delivery(&delivery.delivery_id)
                .await
                .unwrap()
                .is_some(),
            change.is_empty(),
            "{change}"
        );
    }
}

#[tokio::test]
async fn user_review_preserves_history_and_supersedes_unsent_drafts() {
    let store = store().await;
    let task = store
        .create_task_with_files(
            input("proposal"),
            media::Files::default(),
            TaskSpec {
                review_mode: Some(ReviewMode::User),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let id = &task.task_id;
    let waiting = store
        .wait_for_answer(&claim(&store, &task).await, "Format?")
        .await
        .unwrap();
    let mut reply = task.origin.clone();
    reply.source_message_id = "choice".into();
    store
        .answer(&reply, waiting.question_id.as_deref().unwrap(), "Brief")
        .await
        .unwrap();
    let draft = store
        .complete(&claim(&store, &task).await, "draft")
        .await
        .unwrap();
    assert_eq!(draft.status, TaskStatus::InReview);
    let pending = store.attention(None).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].result.is_none());
    let detail = store.attention(Some(id)).await.unwrap();
    assert_eq!(detail[0].result.as_deref(), Some("draft"));
    assert!(!draft.blocked);
    assert!(store.resume(id, 1).await.is_err());
    assert!(store.review(id, 1, None, Some("  ")).await.is_err());
    assert!(store.review(id, 1, Some("luna"), None).await.is_err());
    let old = store.pending_deliveries().await.unwrap().remove(0);
    assert!(old.text.contains("Awaiting your review"));
    let second = store
        .review(id, 1, None, Some("add citations"))
        .await
        .unwrap();
    assert_eq!(second.status, TaskStatus::Todo);
    assert_eq!(second.revision, 2);
    assert_eq!(
        store.decisions(&second).await.unwrap(),
        [("Format?".to_owned(), "Brief".to_owned())]
    );
    assert!(second.result.is_none());
    assert!(store
        .claim_delivery(&old.delivery_id)
        .await
        .unwrap()
        .is_none());
    assert!(store.board(None).await.unwrap()[0].reviews.is_empty());
    let detail = store.board(Some(id)).await.unwrap().remove(0);
    assert_eq!(detail.reviews[0].result, "draft");
    assert_eq!(detail.reviews[0].feedback.as_deref(), Some("add citations"));
    store
        .complete(&claim(&store, &second).await, "updated")
        .await
        .unwrap();
    assert!(store.review(id, 1, None, None).await.is_err());
    let (a, b) = tokio::join!(
        store.review(id, 2, None, None),
        store.review(id, 2, None, None)
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let done = store.get(id).await.unwrap().unwrap();
    assert_eq!(done.status, TaskStatus::Done);
    assert_eq!(done.reviews.len(), 2);
    assert!(done.reviews[1].approved_at.is_some());
    let deliveries = store.pending_deliveries().await.unwrap();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].text, "updated");
}

async fn review_child(store: &TaskStore) -> Result<(Task, Task)> {
    let parent = store.create_task(input("parent")).await?;
    let lease = claim(store, &parent).await;
    let child = store
        .create_child_with_files(
            &lease,
            "analysis",
            "analyze",
            "peer",
            &[],
            TaskSpec {
                review_mode: Some(ReviewMode::Bot),
                ..Default::default()
            },
        )
        .await?;
    store
        .wait_for(&lease, std::slice::from_ref(&child.task_id))
        .await?;
    let draft = store
        .complete(&claim(store, &child).await, "evidence")
        .await?;
    Ok((parent, draft))
}

#[tokio::test]
async fn bot_review_blocks_consumers_and_allows_only_assigner() {
    let store = store().await;
    let (parent, child) = review_child(&store).await.unwrap();
    let id = &child.task_id;
    assert_eq!(store.ready_reviews().await.unwrap().len(), 1);
    assert!(store.ready().await.unwrap().is_empty());
    let (a, b) = tokio::join!(store.claim_review(id, 1), store.claim_review(id, 1));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_some(), b.is_some());
    let review = a.or(b).unwrap();
    let run = review.run_id.as_deref().unwrap();
    store.validate_review(&review, "luna", run).await.unwrap();
    assert!(store.validate_review(&review, "peer", run).await.is_err());
    assert!(store
        .validate_review(&review, "luna", "different")
        .await
        .is_err());
    assert!(store.review(id, 1, None, None).await.is_err());
    assert!(store.review(id, 1, Some("peer"), None).await.is_err());
    let revised = store
        .review(id, 1, Some("luna"), Some("expand"))
        .await
        .unwrap();
    assert!(store.validate_review(&review, "luna", run).await.is_err());
    store
        .complete(&claim(&store, &revised).await, "more evidence")
        .await
        .unwrap();
    assert!(store.ready().await.unwrap().is_empty());
    store.claim_review(id, 2).await.unwrap().unwrap();
    store.review(id, 2, Some("luna"), None).await.unwrap();
    assert_eq!(store.ready().await.unwrap()[0].task_id, parent.task_id);
    assert!(store.pending_deliveries().await.unwrap().is_empty());
}

#[tokio::test]
async fn expired_reviews_escalate_privately_and_cancelled_reviews_never_return() {
    for cancel in [false, true] {
        let store = store().await;
        let (parent, child) = review_child(&store).await.unwrap();
        let id = &child.task_id;
        store.claim_review(id, 1).await.unwrap().unwrap();
        if cancel {
            store.cancel(&parent.task_id, 1).await.unwrap();
        }
        sqlx::query("UPDATE task_reviews SET claimed_until=0 WHERE claimed_until IS NOT NULL")
            .execute(store.pool.as_ref())
            .await
            .unwrap();
        store.recover().await.unwrap();
        store.release_review(id, 1).await.unwrap();
        assert!(store.review(id, 1, Some("luna"), None).await.is_err());
        assert_eq!(store.review(id, 1, None, None).await.is_ok(), !cancel);
        assert!(store.pending_deliveries().await.unwrap().is_empty());
        assert!(store.next_wake().await.unwrap().is_none());
    }
}

#[tokio::test]
async fn aborted_review_run_cannot_publish_a_decision() {
    let store = store().await;
    let (_, child) = review_child(&store).await.unwrap();
    let id = &child.task_id;
    let review = store.claim_review(id, 1).await.unwrap().unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at,abort_requested)
        VALUES(?,'assistant','running','chat','test','p','m','now','now',1)")
        .bind(&review.run_id).execute(store.pool.as_ref()).await.unwrap();
    assert!(store.review(id, 1, Some("luna"), None).await.is_err());
    let pending = store.get(id).await.unwrap().unwrap();
    assert_eq!(pending.status, TaskStatus::InReview);
    assert!(pending.reviews[0].approved_at.is_none());
    store.release_review(id, 1).await.unwrap();
    assert_eq!(
        store.get(id).await.unwrap().unwrap().review_mode,
        ReviewMode::User
    );
}

#[tokio::test]
async fn channel_assignment_requires_current_seat_and_original_return_address() {
    let worker = "11111111-1111-4111-8111-111111111111";
    let store = store().await;
    let pool = store.pool.as_ref();
    sqlx::raw_sql(
        "INSERT INTO bots(id,slug) VALUES('11111111-1111-4111-8111-111111111111','worker');
         INSERT INTO bot_telegram_connections(agent_id,allowed_chat_id,state) SELECT id,9,'connected' FROM bots WHERE is_main=1;
         INSERT INTO channels(id,platform,external_chat_id,external_thread_id,kind,state,conversation_id) VALUES ('chan','telegram','-7','12','topic','active','channel:chan');
         INSERT INTO channel_seats(channel_id,bot_id,role) SELECT 'chan',id,'lead' FROM bots WHERE is_main=1;
         INSERT INTO channel_seats(channel_id,bot_id,role) VALUES('chan','11111111-1111-4111-8111-111111111111','observer');
         INSERT INTO channel_messages(id,channel_id,direction,platform_message_id,sender_user_id,text,state) VALUES ('source','chan','in','88','9','hello','routed');
         INSERT INTO context_channel_accounts SELECT 'source',id,'telegram:42' FROM bots WHERE is_main=1;
         INSERT INTO channel_message_turns SELECT 'source',id,'receipt' FROM bots WHERE is_main=1;
         INSERT INTO memory_lessons(id,scope,owner,content,provenance,updated_at) VALUES('a','bot:11111111-1111-4111-8111-111111111111','11111111-1111-4111-8111-111111111111','Render private','test','now');"
    ).execute(pool).await.unwrap();
    let mut task = input("channel");
    task.origin = sqlx::query_scalar::<_, Json<TaskOrigin>>(
        "SELECT origin FROM task_external_sources WHERE receipt_id='receipt'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
    .0;
    task.assignee_bot_id = worker.into();
    assert!(store.create_task(task.clone()).await.is_err());
    sqlx::query("UPDATE channel_seats SET role='member' WHERE bot_id='11111111-1111-4111-8111-111111111111'")
        .execute(pool)
        .await.unwrap();
    let root = store.create_task(task).await.unwrap();
    let lease = claim(&store, &root).await;
    let context = crate::runtime_context::ToolExecutionContext {
        actor_id: worker.into(),
        conversation_id: Some(root.execution_conversation_id.clone()),
        run_id: lease.task.run_id.clone(),
        trigger: crate::runtime_context::RunTrigger::Task,
        turn: crate::caller::TurnAuthority::Background,
        ..Default::default()
    };
    let directory = || crate::tools::manage_bots::search(&context, &store.pool, None, None);
    let found = directory().await.unwrap();
    assert_eq!(found["items"].as_array().unwrap().len(), 1);
    assert_eq!(found["items"][0]["bot_id"], root.origin.reply_bot_id);
    let msg = store
        .recall(
            &lease,
            worker,
            None,
            crate::pinned_instructions::PinnedInstructions::new(store.pool.clone(), 2000),
            Default::default(),
        )
        .await
        .unwrap()
        .0
        .unwrap();
    assert!(!msg.content.contains("Render private"));
    assert!(store
        .reassign_task(&root.task_id, 1, "outsider")
        .await
        .is_err());
    sqlx::query("UPDATE channels SET external_thread_id='13'")
        .execute(pool)
        .await
        .unwrap();
    assert!(store.worker_tasks(&lease).await.is_err());
    sqlx::raw_sql(
        "UPDATE channels SET external_thread_id='12';
                   DELETE FROM channel_seats WHERE bot_id='11111111-1111-4111-8111-111111111111';",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(directory().await.is_err());
    assert!(store
        .recall(
            &lease,
            worker,
            None,
            crate::pinned_instructions::PinnedInstructions::new(store.pool.clone(), 2000),
            Default::default()
        )
        .await
        .is_err());
    assert!(!store.renew(&lease).await.unwrap());
    assert!(store.complete(&lease, "stale").await.is_err());
}

#[tokio::test]
async fn board_review_learns_only_verified_corrections_for_the_worker() {
    let practice = "Citations let readers verify factual claims.";
    let evidence = "Source table A";
    for (verified, include_lesson, forgotten) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let store = store().await;
        let pool = store.pool.as_ref();
        if verified {
            sqlx::raw_sql(
                "INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('chat','Work','session','now','now');
                 INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('inbound','chat','user','Research','now');"
            ).execute(pool).await.unwrap();
        }
        let mut request = input("research");
        request.origin.requester_id = "local".into();
        request.assignee_bot_id = "peer".into();
        let task = store
            .create_task_with_files(
                request,
                media::Files::default(),
                TaskSpec {
                    review_mode: Some(ReviewMode::Bot),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let id = &task.task_id;
        store
            .complete(&claim(&store, &task).await, "Sales doubled")
            .await
            .unwrap();
        store.claim_review(id, 1).await.unwrap().unwrap();
        let feedback = format!("The sales claim lacks a source.\nPractice: {practice}");
        let revised = store
            .review(id, 1, Some("luna"), Some(&feedback))
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM memory_lessons")
                .fetch_one(pool)
                .await
                .unwrap(),
            0
        );
        store
            .complete(
                &claim(&store, &revised).await,
                "Sales doubled. Source table A",
            )
            .await
            .unwrap();
        let mut review = store.claim_review(id, 2).await.unwrap().unwrap();
        let note: ReviewLesson = serde_json::from_value(
            serde_json::json!({ "practice":practice, "evidence": evidence }),
        )
        .unwrap();
        for (practice, evidence) in [
            ("The sales claim lacks a source.", evidence),
            ("Invented guidance never given by the reviewer.", evidence),
            ("Citations let readers verify", evidence),
            (practice, "Sales doubled"),
            (practice, "An invented source"),
        ] {
            let invalid: ReviewLesson = serde_json::from_value(
                serde_json::json!({ "practice":practice, "evidence":evidence }),
            )
            .unwrap();
            assert!(invalid.practice_for(&review).is_none());
        }
        for ambiguous in [
            format!("Missing source.\n{practice}"),
            format!("Missing source.\nPractice: Something else.\nPractice: {practice}"),
            format!("Practice: {practice}"),
        ] {
            review.reviews[0].feedback = Some(ambiguous);
            assert!(note.practice_for(&review).is_none());
        }
        let run = review.run_id.as_deref().unwrap();
        assert!(store
            .review_with_lesson(id, 2, Some("luna"), None, Some(("wrong-run", &note)))
            .await
            .is_err());
        sqlx::query(
            "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at,model_id,expires_at)
             VALUES ('model','peer','bot:peer',?1,'fixture','now','v1',NULL),
                    ('expired','peer','bot:peer',?1,'fixture','now',NULL,'2000-01-01')",
        ).bind(practice).execute(pool).await.unwrap();
        if forgotten {
            sqlx::query(
                "INSERT INTO memory_lessons(id,owner,scope,content,provenance,updated_at,removed_at)
                 VALUES ('removed','peer','bot:peer',?1,'fixture','now','now')",
            ).bind(practice).execute(pool).await.unwrap();
        }
        let lesson = include_lesson.then_some((run, &note));
        store
            .review_with_lesson(id, 2, Some("luna"), None, lesson)
            .await
            .unwrap();
        assert!(store
            .review_with_lesson(id, 2, Some("luna"), None, lesson)
            .await
            .is_err());
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT owner,scope,content,provenance FROM memory_lessons WHERE provenance<>'fixture'",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        if verified && include_lesson && !forgotten {
            let mut next = input("citations");
            next.goal = "Use citations to verify factual claims".into();
            next.assignee_bot_id = "peer".into();
            next.origin.requester_id = "local".into();
            let next = store.create_task(next).await.unwrap();
            let tools = crate::tool_registry::SessionToolContext::new(vec![]);
            let (message, _) = store
                .recall(
                    &claim(&store, &next).await,
                    "peer",
                    None,
                    crate::pinned_instructions::PinnedInstructions::new(store.pool.clone(), 2000),
                    crate::memory::unified::RecallEnvironment::new("v2", &tools),
                )
                .await
                .unwrap();
            let recalled = message.unwrap().content;
            assert!(recalled.contains(practice));
            assert!(!recalled.contains("sales claim"));
            assert!(!recalled.contains(evidence));
            assert_eq!(
                rows,
                vec![(
                    "peer".into(),
                    "bot:peer".into(),
                    practice.into(),
                    format!("board:{id}:2")
                )]
            );
        } else {
            assert!(rows.is_empty());
        }
    }
}

#[path = "tracking_tests.rs"]
mod tracking_tests;
