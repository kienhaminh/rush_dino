use super::*;

async fn setup_store() -> BotTaskStore {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap(),
    );
    std::mem::forget(dir);
    BotTaskStore::new(pool)
}

#[tokio::test]
async fn crud_dispatch_and_message_sync_lifecycle() {
    let store = setup_store().await;

    let err = store
        .create(CreateBotTaskInput {
            title: "   ".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Validation(_)));

    let created = store
        .create(CreateBotTaskInput {
            title: "Audit API error paths".to_owned(),
            description: "Check 4xx/5xx responses".to_owned(),
            priority: Some("high".to_owned()),
            assigned_agent: Some("Scout".to_owned()),
            labels: vec!["backend".to_owned(), "Backend".to_owned()],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(created.status, BotTaskStatus::Todo);
    assert_eq!(created.priority, BotTaskPriority::High);
    assert_eq!(created.assigned_agent.as_deref(), Some("scout"));
    assert_eq!(created.labels, vec!["backend"]);

    let dispatched = store
        .mark_dispatched(&created.id, "scout", "msg-123")
        .await
        .unwrap();
    assert_eq!(dispatched.status, BotTaskStatus::InProgress);
    assert_eq!(dispatched.last_message_id.as_deref(), Some("msg-123"));

    let synced = store
        .sync_from_message("msg-123", BotTaskStatus::Completed)
        .await
        .unwrap();
    assert!(synced);

    let after = store.get(&created.id).await.unwrap().unwrap();
    assert_eq!(after.status, BotTaskStatus::Completed);
    assert!(after.completed_at.is_some());

    // Clearing assignee with empty string and filtering works cleanly.
    let cleared = store
        .update(
            &created.id,
            UpdateBotTaskInput {
                assigned_agent: Some(String::new()),
                status: Some("backlog".to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(cleared.assigned_agent, None);
    assert_eq!(cleared.completed_at, None);

    let unassigned = store.list(None, Some("unassigned"), None).await.unwrap();
    assert_eq!(unassigned.len(), 1);

    assert!(store.delete(&created.id).await.unwrap());
    assert!(store.get(&created.id).await.unwrap().is_none());
}
