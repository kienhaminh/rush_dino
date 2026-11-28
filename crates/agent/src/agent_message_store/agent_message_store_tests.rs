use super::{inbox_conversation_id, inbox_queue_key, origin_of_conversation};

#[test]
fn a_message_without_an_origin_uses_the_teammate_queue() {
    // Without an origin (the HTTP route, a legacy row) the teammate keeps one queue.
    assert_eq!(inbox_queue_key("ankylo", None), "ankylo");
}

#[test]
fn a_reply_from_an_inbox_turn_keeps_the_conversation_the_work_came_from() {
    assert_eq!(origin_of_conversation(Some("desktop")), Some("desktop"));
    assert_eq!(
        origin_of_conversation(Some("inbox-rex@desktop")),
        Some("desktop")
    );
    assert_eq!(origin_of_conversation(Some("inbox-rex")), None);
    assert_eq!(origin_of_conversation(None), None);
}

#[test]
fn each_queue_has_its_own_inbox_conversation() {
    assert_eq!(
        inbox_conversation_id("Ankylo", "Ankylo@desktop"),
        "inbox-ankylo@desktop"
    );
    assert_eq!(inbox_conversation_id("Ankylo", "Ankylo"), "inbox-ankylo");
    assert_eq!(
        inbox_conversation_id("Code Reviewer", "Code Reviewer"),
        "inbox-code-reviewer"
    );
}

#[tokio::test]
async fn messages_to_one_teammate_from_two_conversations_land_in_two_queues() {
    use crate::runtime_context::{with_tool_execution_context, ToolExecutionContext};

    let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let pool = std::sync::Arc::new(pool);
    let store = super::AgentMessageStore::new(pool.clone());
    let context = |conversation: &str| ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some(conversation.into()),
        run_id: None,
        delegation_depth: 0,
        turn: crate::caller::Turn::Agent,
        permission_policy: crate::caller::PermissionPolicy::default(),
        permission_task: None,
        workspace_override: None,
        workspace_fenced: false,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ..Default::default()
    };
    for conversation in ["desktop", "chat-7"] {
        with_tool_execution_context(
            context(conversation),
            store.send(
                "main",
                "ankylo",
                "fix it",
                super::AgentMessageState::Pending,
                None,
            ),
        )
        .await
        .unwrap();
    }
    let mut keys: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT queue_key FROM agent_messages WHERE to_agent='ankylo'")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    keys.sort();
    assert_eq!(keys, ["ankylo@chat-7", "ankylo@desktop"]);
}

#[tokio::test]
async fn queued_policy_survives_but_unproven_task_does_not_authorize_review() {
    use crate::caller::PermissionPolicy;
    use crate::runtime_context::with_tool_execution_context;

    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("queue.db");
    let pool = std::sync::Arc::new(rushdino_common::db::init_pool(&path).await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = super::AgentMessageStore::new(pool.clone());
    let caller = crate::caller::Caller {
        actor: "main".into(),
        permission_policy: PermissionPolicy::FullAccess,
        permission_task: Some("original operator task".into()),
        ..Default::default()
    };
    let sent = with_tool_execution_context(
        caller.context(),
        store.send(
            "main",
            "ankylo",
            "task",
            super::AgentMessageState::Pending,
            None,
        ),
    )
    .await
    .unwrap();
    assert!(sent.permission_task.is_none());
    drop(store);
    pool.close().await;
    drop(pool);
    let pool = std::sync::Arc::new(rushdino_common::db::init_pool(&path).await.unwrap());
    let reopened = super::AgentMessageStore::new(pool.clone());
    let recovered = reopened
        .claim_next_pending("ankylo")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered.permission_policy, PermissionPolicy::FullAccess);
    assert!(recovered.permission_task.is_none());
    let saved: Option<String> =
        sqlx::query_scalar("SELECT permission_task FROM agent_messages WHERE id = ?")
            .bind(&sent.id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(saved.as_deref(), Some("original operator task"));
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,read,state,created_at,queue_key,permission_task) VALUES ('legacy','main','stego','task',0,'pending','2020','stego','untrusted legacy task')")
        .execute(pool.as_ref()).await.unwrap();
    let legacy = reopened.claim_next_pending("stego").await.unwrap().unwrap();
    assert_eq!(legacy.permission_policy, PermissionPolicy::Standard);
    assert!(legacy.permission_task.is_none());
    let legacy_saved: Option<String> =
        sqlx::query_scalar("SELECT permission_task FROM agent_messages WHERE id = 'legacy'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(legacy_saved.as_deref(), Some("untrusted legacy task"));
    let public_message = serde_json::to_value(sent).unwrap();
    let object = public_message.as_object().unwrap();
    assert!(!object.contains_key("permission_policy"));
    assert!(!object.contains_key("permission_task"));
}

#[tokio::test]
async fn assignment_tier_survives_queue_and_ordinary_messages_remain_unrouted() {
    let pool = std::sync::Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = super::AgentMessageStore::new(pool);
    store
        .send_assignment(
            "main",
            "ankylo",
            "task",
            super::AgentMessageState::Pending,
            ("deep", "test-profile", "test-model"),
        )
        .await
        .unwrap();
    let assignment = store.claim_next_pending("ankylo").await.unwrap().unwrap();
    assert_eq!(assignment.assignment_tier.as_deref(), Some("deep"));
    assert_eq!(
        assignment.assignment_profile_id.as_deref(),
        Some("test-profile")
    );
    assert_eq!(assignment.assignment_model.as_deref(), Some("test-model"));
    let ordinary = store
        .send(
            "main",
            "stego",
            "hello",
            super::AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .get(&ordinary.id)
            .await
            .unwrap()
            .unwrap()
            .assignment_tier,
        None
    );
}

#[tokio::test]
async fn reconcile_interrupted_processing_fails_processing_only_and_syncs_dependents() {
    let pool = std::sync::Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = super::AgentMessageStore::new(pool.clone());

    let processing = store
        .send_structured(super::SendMessageOptions {
            from: "main".to_owned(),
            to: "ankylo".to_owned(),
            content: "stuck build".to_owned(),
            state: super::AgentMessageState::Processing,
            loop_id: Some("loop-1".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let pending = store
        .send(
            "main",
            "ankylo",
            "queued next",
            super::AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO agent_loops \
         (id, agent_id, name, prompt, interval_secs, cron_expr, enabled, model_tier, \
          timezone, quiet_if_empty, next_run_at, last_run_at, last_message_id, last_status, last_error, created_at, updated_at) \
         VALUES ('loop-1', 'ankylo', 'check', 'run', 60, NULL, 1, NULL, NULL, 0, NULL, NULL, NULL, NULL, NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO agent_loop_runs \
         (id, loop_id, agent_id, message_id, status, summary, error, started_at, finished_at) \
         VALUES ('loop-run-1', 'loop-1', 'ankylo', ?1, 'dispatched', NULL, NULL, '2026-01-01T00:00:00Z', NULL)",
    )
    .bind(&processing.id)
    .execute(pool.as_ref())
    .await
    .unwrap();

    let tasks = crate::bot_tasks::BotTaskStore::new(pool.clone());
    let task = tasks
        .create(crate::bot_tasks::CreateBotTaskInput {
            title: "Build task".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap();
    tasks
        .mark_dispatched(&task.id, "ankylo", &processing.id)
        .await
        .unwrap();

    let count = store
        .reconcile_interrupted_processing("server restarted before inbox message finished")
        .await
        .unwrap();
    assert_eq!(count, 1);

    let after_processing = store.get(&processing.id).await.unwrap().unwrap();
    assert_eq!(after_processing.state, super::AgentMessageState::Failed);
    assert_eq!(
        after_processing.failure_reason.as_deref(),
        Some("server restarted before inbox message finished")
    );
    let after_pending = store.get(&pending.id).await.unwrap().unwrap();
    assert_eq!(after_pending.state, super::AgentMessageState::Pending);

    let updated_task = tasks.get(&task.id).await.unwrap().unwrap();
    assert_eq!(updated_task.status, crate::bot_tasks::BotTaskStatus::Blocked);

    let loop_status: String =
        sqlx::query_scalar("SELECT status FROM agent_loop_runs WHERE id = 'loop-run-1'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(loop_status, "failed");
}

#[tokio::test]
async fn fail_undelivered_for_agent_clears_pending_and_processing_for_deleted_bot() {
    let pool = std::sync::Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = super::AgentMessageStore::new(pool);

    let deleted_pending = store
        .send(
            "main",
            "vanished",
            "pending work",
            super::AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    let deleted_processing = store
        .send(
            "main",
            "vanished",
            "active work",
            super::AgentMessageState::Processing,
            None,
        )
        .await
        .unwrap();
    let other_pending = store
        .send(
            "main",
            "keeper",
            "still waiting",
            super::AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    let count = store
        .fail_undelivered_for_agent("vanished", "recipient bot was deleted")
        .await
        .unwrap();
    assert_eq!(count, 2);

    assert_eq!(
        store.get(&deleted_pending.id).await.unwrap().unwrap().state,
        super::AgentMessageState::Failed
    );
    assert_eq!(
        store
            .get(&deleted_processing.id)
            .await
            .unwrap()
            .unwrap()
            .state,
        super::AgentMessageState::Failed
    );
    assert_eq!(
        store.get(&other_pending.id).await.unwrap().unwrap().state,
        super::AgentMessageState::Pending
    );
}
