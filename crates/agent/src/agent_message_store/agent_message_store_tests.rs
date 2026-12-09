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
    use crate::runtime_context::ToolExecutionContext;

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
        workspace_override: None,
        workspace_fenced: false,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ..Default::default()
    };
    for conversation in ["desktop", "chat-7"] {
        store
            .send_structured(
                super::SendMessageOptions {
                    from: "main".to_owned(),
                    to: "ankylo".to_owned(),
                    content: "fix it".to_owned(),
                    state: super::AgentMessageState::Pending,
                    ..Default::default()
                }
                .with_execution_context(&context(conversation)),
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

    // The interrupted task is not replayed; Main is asked to finish it instead.
    let blockers: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT from_agent, state, content FROM agent_messages \
         WHERE to_agent = 'main' AND kind = 'blocker'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(blockers.len(), 1, "{blockers:?}");
    let (from, state, content) = &blockers[0];
    assert_eq!(from, "ankylo");
    assert_eq!(state, "pending");
    assert!(
        content.contains("interrupted by a server restart"),
        "{content}"
    );
    assert!(content.contains("`ankylo`"), "{content}");
    assert!(content.contains("stuck build"), "{content}");

    let updated_task = tasks.get(&task.id).await.unwrap().unwrap();
    assert_eq!(
        updated_task.status,
        crate::bot_tasks::BotTaskStatus::Blocked
    );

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

#[tokio::test]
async fn main_queues_route_by_origin_and_coalesce_ready_deliverables() {
    let pool = std::sync::Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = super::AgentMessageStore::new(pool.clone());

    // Routine/Telegram turn vs Desktop mission deliverables land in separate `main@*` queues.
    let telegram_msg = store
        .send_structured(super::SendMessageOptions {
            from: "chan-telegram-1".to_owned(),
            to: "main".to_owned(),
            content: "hello from telegram".to_owned(),
            state: super::AgentMessageState::Pending,
            root_chat_conversation_id: Some("chan-telegram-1".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let d1 = store
        .send_structured(super::SendMessageOptions {
            from: "scout".to_owned(),
            to: "main".to_owned(),
            content: "part 1".to_owned(),
            state: super::AgentMessageState::Pending,
            mission_id: Some("mission-1".to_owned()),
            root_chat_conversation_id: Some("desktop".to_owned()),
            kind: Some("deliverable".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let d2 = store
        .send_structured(super::SendMessageOptions {
            from: "builder".to_owned(),
            to: "main".to_owned(),
            content: "part 2".to_owned(),
            state: super::AgentMessageState::Pending,
            mission_id: Some("mission-1".to_owned()),
            root_chat_conversation_id: Some("desktop".to_owned()),
            kind: Some("deliverable".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();

    let mut queue_keys: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT queue_key FROM agent_messages WHERE to_agent='main'")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    queue_keys.sort();
    assert_eq!(queue_keys, ["main@chan-telegram-1", "main@desktop"]);

    // Claiming first deliverable + draining mission deliverables coalesces both desktop replies.
    let first = store
        .claim_next_pending("main@desktop")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.id, d1.id);
    let extra = store
        .claim_pending_mission_deliverables("main@desktop", "mission-1")
        .await
        .unwrap();
    assert_eq!(extra.len(), 1);
    assert_eq!(extra[0].id, d2.id);

    // Telegram queue remains independently claimable.
    let tg = store
        .claim_next_pending("main@chan-telegram-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tg.id, telegram_msg.id);

    // Dynamic `list_page_filtered` filters by mission_id and kind cleanly.
    let filtered = store
        .list_page_filtered(
            10,
            None,
            None,
            Some(super::AgentMessageState::Processing),
            None,
            None,
            Some("deliverable"),
            Some("mission-1"),
        )
        .await
        .unwrap();
    assert_eq!(filtered.len(), 2);
}

#[tokio::test]
async fn one_interrupted_chain_asks_main_to_recover_it_once() {
    let pool = std::sync::Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = super::AgentMessageStore::new(pool.clone());
    for (from, to, content, hop) in [
        ("main", "alpha", "plan it", 0),
        ("alpha", "beta", "build it", 1),
    ] {
        store
            .send_structured(super::SendMessageOptions {
                from: from.to_owned(),
                to: to.to_owned(),
                content: content.to_owned(),
                state: super::AgentMessageState::Processing,
                mission_id: Some("mission-1".to_owned()),
                root_chat_conversation_id: Some("desktop".to_owned()),
                hop_count: Some(hop),
                ..Default::default()
            })
            .await
            .unwrap();
    }

    let count = store
        .reconcile_interrupted_processing("restarted")
        .await
        .unwrap();
    assert_eq!(count, 2);
    let blockers: Vec<(String, String)> = sqlx::query_as(
        "SELECT from_agent, content FROM agent_messages WHERE to_agent = 'main' AND kind = 'blocker'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(blockers.len(), 1, "{blockers:?}");
    let (from, content) = &blockers[0];
    assert_eq!(from, "alpha");
    assert!(
        content.contains("plan it") && content.contains("build it"),
        "{content}"
    );
}
