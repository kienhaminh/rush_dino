use super::*;

async fn track(store: &TaskStore, key: &str) -> Result<Task> {
    store
        .create_task_with_files(
            input(key),
            media::Files::default(),
            TaskSpec {
                mode: TaskMode::Tracking,
                review_mode: Some(ReviewMode::User),
                ..Default::default()
            },
        )
        .await
}

async fn activate(store: &TaskStore, task: &Task, bot: &str) -> Result<Task> {
    store
        .update_tracking(
            &task.origin,
            &task.task_id,
            task.revision,
            TrackingAction::Activate { bot, run: "direct" },
        )
        .await
}

async fn done(store: &TaskStore, task: &Task) -> Result<Task> {
    store
        .update_tracking(
            &task.origin,
            &task.task_id,
            task.revision,
            TrackingAction::MarkDone,
        )
        .await
}

#[tokio::test]
async fn tracking_survives_recovery_without_wake_or_lease() {
    let store = store().await;
    let item = track(&store, "shopping").await.unwrap();
    store.recover().await.unwrap();
    assert!(store.ready().await.unwrap().is_empty());
    assert!(store.next_wake().await.unwrap().is_none());
    assert!(store
        .claim(&item.task_id, item.revision)
        .await
        .unwrap()
        .is_none());
    let board = store.board(None).await.unwrap();
    assert_eq!(board[0].mode, TaskMode::Tracking);
    assert_eq!(board[0].due_at, Some(10));
    assert!(store.attention(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn tracking_replay_cannot_convert_to_execution() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    assert_eq!(track(&store, "one").await.unwrap().task_id, item.task_id);
    assert!(store
        .create_task_with_files(
            input("one"),
            media::Files::default(),
            TaskSpec {
                review_mode: Some(ReviewMode::User),
                ..Default::default()
            }
        )
        .await
        .is_err());
    assert!(store.ready().await.unwrap().is_empty());
}

#[tokio::test]
async fn tracking_list_filters_mode_and_source() {
    let store = store().await;
    let item = track(&store, "shopping").await.unwrap();
    let job = store.create_task(input("job")).await.unwrap();
    for expected in [&item, &job] {
        let rows = store
            .visible_tasks(&item.origin, Some(expected.mode), 0)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].task_id, expected.task_id);
    }
    let mut foreign = item.origin.clone();
    foreign.thread_id = Some("other".into());
    assert!(store
        .visible_tasks(&foreign, None, 0)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn tracking_cannot_be_changed_from_another_requester() {
    let store = store().await;
    let mut item = track(&store, "private").await.unwrap();
    start_delegation(&store).await.unwrap();
    item.origin.requester_id = "someone-else".into();
    assert!(activate(&store, &item, "luna").await.is_err());
    assert!(done(&store, &item).await.is_err());
    assert_eq!(store.get(&item.task_id).await.unwrap().unwrap().revision, 1);
}

#[tokio::test]
async fn tracking_edit_stays_passive_and_invalidates_old_revision() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    let updated = store.revise(&item.task_id, 1, "updated").await.unwrap();
    assert_eq!(updated.mode, TaskMode::Tracking);
    assert!(done(&store, &item).await.is_err());
    assert!(store.ready().await.unwrap().is_empty());
    assert!(done(&store, &updated).await.is_ok());
}

#[tokio::test]
async fn tracking_done_has_no_submission_or_delivery() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    let closed = done(&store, &item).await.unwrap();
    assert_eq!(closed.status, TaskStatus::Done);
    assert!(closed.result.is_none());
    assert!(closed.reviews.is_empty());
    assert!(store.pending_deliveries().await.unwrap().is_empty());
    assert!(done(&store, &closed).await.is_err());
}

#[tokio::test]
async fn tracking_cancel_is_terminal() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    let cancelled = store.cancel(&item.task_id, 1).await.unwrap();
    start_delegation(&store).await.unwrap();
    assert!(activate(&store, &cancelled, "luna").await.is_err());
    assert!(done(&store, &cancelled).await.is_err());
    assert!(store.ready().await.unwrap().is_empty());
}

#[tokio::test]
async fn tracking_activation_keeps_identity_and_waits_for_turn_end() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    start_delegation(&store).await.unwrap();
    let job = activate(&store, &item, "luna").await.unwrap();
    assert_eq!(job.task_id, item.task_id);
    assert_eq!(job.revision, 2);
    assert_eq!(job.mode, TaskMode::Execution);
    assert!(store.has_task_reply("direct").await.unwrap());
    assert!(store.ready().await.unwrap().is_empty());
    assert!(activate(&store, &item, "luna").await.is_err());
    close_delegation(&store).await.unwrap();
    assert_eq!(store.ready().await.unwrap().len(), 1);
    assert_eq!(store.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn tracking_activation_requires_live_turn() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    start_delegation(&store).await.unwrap();
    close_delegation(&store).await.unwrap();
    assert!(activate(&store, &item, "luna").await.is_err());
    assert!(store.reassign_task(&item.task_id, 1, "peer").await.is_err());
    assert!(store.ready().await.unwrap().is_empty());
}

#[tokio::test]
async fn tracking_self_assignment_preserves_user_review() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    start_delegation(&store).await.unwrap();
    let job = activate(&store, &item, "luna").await.unwrap();
    close_delegation(&store).await.unwrap();
    let draft = store
        .complete(&claim(&store, &job).await, "draft")
        .await
        .unwrap();
    assert_eq!(draft.status, TaskStatus::InReview);
    assert_eq!(draft.review_mode, ReviewMode::User);
    assert!(done(&store, &draft).await.is_err());
    assert_eq!(store.attention(None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn tracking_peer_assignment_requires_assigner_review() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    start_delegation(&store).await.unwrap();
    let job = activate(&store, &item, "peer").await.unwrap();
    close_delegation(&store).await.unwrap();
    let draft = store
        .complete(&claim(&store, &job).await, "draft")
        .await
        .unwrap();
    assert_eq!(draft.status, TaskStatus::InReview);
    assert_eq!(draft.reviewer_bot_id.as_deref(), Some("luna"));
    assert_eq!(store.ready_reviews().await.unwrap().len(), 1);
    assert!(store.pending_deliveries().await.unwrap().is_empty());
}

#[tokio::test]
async fn tracking_cannot_supply_worker_evidence() {
    let store = store().await;
    let item = track(&store, "one").await.unwrap();
    let closed = done(&store, &item).await.unwrap();
    let linked = store
        .create_task_with_files(
            input("job"),
            media::Files::default(),
            TaskSpec {
                depends_on: std::slice::from_ref(&closed.task_id),
                ..Default::default()
            },
        )
        .await;
    assert!(linked.is_err());
    assert_eq!(store.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn tracking_pages_keep_old_open_items_before_newer_completions() {
    let store = store().await;
    let open = track(&store, "first").await.unwrap();
    let mut ids = Vec::new();
    for n in 0..50 {
        let item = track(&store, &format!("new-{n}")).await.unwrap();
        ids.push(done(&store, &item).await.unwrap().task_id);
    }
    ids.sort();
    // Force a tie on every completion to exercise the stable task ID ordering.
    sqlx::query("UPDATE tasks SET created_at=(status='done')")
        .execute(store.pool.as_ref())
        .await
        .unwrap();
    let mode = Some(TaskMode::Tracking);
    let first = store.visible_tasks(&open.origin, mode, 0).await.unwrap();
    let second = store.visible_tasks(&open.origin, mode, 50).await.unwrap();
    assert_eq!(first.len(), 50);
    assert_eq!(second.len(), 1);
    assert_eq!(first[0].task_id, open.task_id);
    assert_eq!(
        first
            .into_iter()
            .skip(1)
            .chain(second)
            .map(|item| item.task_id)
            .collect::<Vec<_>>(),
        ids
    );
}

#[tokio::test]
async fn tracking_offset_counts_only_matching_mode_and_source() {
    let store = store().await;
    let first = track(&store, "first").await.unwrap();
    let last = track(&store, "last").await.unwrap();
    done(&store, &last).await.unwrap();
    store.create_task(input("job")).await.unwrap();
    let mut other = input("foreign");
    other.origin.account_id = Some("other".into());
    store
        .create_task_with_files(
            other,
            media::Files::default(),
            TaskSpec {
                mode: TaskMode::Tracking,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let page = store
        .visible_tasks(&first.origin, Some(TaskMode::Tracking), 1)
        .await
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].task_id, last.task_id);
}
