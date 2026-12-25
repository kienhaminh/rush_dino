use super::{inbox_conversation_id, inbox_queue_key, origin_of_conversation};

async fn test_pool() -> std::sync::Arc<sqlx::SqlitePool> {
    std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap())
}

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

    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool.clone());
    let context = |conversation: &str| ToolExecutionContext {
        actor_id: main_id.clone(),
        actor_is_main: true,
        session_id: None,
        conversation_id: Some(conversation.into()),
        run_id: None,
        delegation_depth: 0,
        turn: crate::caller::TurnAuthority::Agent,
        workspace_override: None,
        space_binding: crate::space_binding::SpaceBinding::None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ..Default::default()
    };
    for conversation in ["desktop", "chat-7"] {
        store
            .send_structured(
                super::SendMessageOptions {
                    from: main_id.clone(),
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
        sqlx::query_scalar("SELECT DISTINCT queue_key FROM bot_messages WHERE to_agent='ankylo'")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    keys.sort();
    assert_eq!(keys, ["ankylo@chat-7", "ankylo@desktop"]);
}

#[tokio::test]
async fn assignment_tier_survives_queue_and_ordinary_messages_remain_unrouted() {
    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool);
    store
        .send_assignment(
            &main_id,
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
            &main_id,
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
    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool.clone());

    let processing = store
        .send_structured(super::SendMessageOptions {
            from: main_id.clone(),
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
            &main_id,
            "ankylo",
            "queued next",
            super::AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO routines \
         (id, agent_id, name, prompt, interval_secs, cron_expr, enabled, model_tier, \
          timezone, quiet_if_empty, next_run_at, last_run_at, last_message_id, last_status, last_error, created_at, updated_at) \
         VALUES ('loop-1', 'ankylo', 'check', 'run', 60, NULL, 1, NULL, NULL, 0, NULL, NULL, NULL, NULL, NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO routine_runs \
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
    assert_eq!(
        store
            .reconcile_interrupted_processing("server restarted again")
            .await
            .unwrap(),
        0
    );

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
        "SELECT from_agent, state, content FROM bot_messages \
         WHERE to_agent = (SELECT id FROM bots WHERE is_main=1) AND kind = 'blocker'",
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
        crate::bot_tasks::BotTaskStatus::InProgress
    );

    let loop_status: String =
        sqlx::query_scalar("SELECT status FROM routine_runs WHERE id = 'loop-run-1'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(loop_status, "failed");
}

#[tokio::test]
async fn fail_undelivered_for_agent_clears_pending_and_processing_for_deleted_bot() {
    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool);

    let deleted_pending = store
        .send(
            &main_id,
            "vanished",
            "pending work",
            super::AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    let deleted_processing = store
        .send(
            &main_id,
            "vanished",
            "active work",
            super::AgentMessageState::Processing,
            None,
        )
        .await
        .unwrap();
    let other_pending = store
        .send(
            &main_id,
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
    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool.clone());

    // Routine/Telegram turn vs Desktop mission deliverables land in separate `main@*` queues.
    let telegram_msg = store
        .send_structured(super::SendMessageOptions {
            from: "chan-telegram-1".to_owned(),
            to: main_id.clone(),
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
            to: main_id.clone(),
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
            to: main_id.clone(),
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
        sqlx::query_scalar("SELECT DISTINCT queue_key FROM bot_messages WHERE to_agent=(SELECT id FROM bots WHERE is_main=1)")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    queue_keys.sort();
    assert_eq!(
        queue_keys,
        [
            format!("{main_id}@chan-telegram-1"),
            format!("{main_id}@desktop")
        ]
    );

    // Claiming first deliverable + draining mission deliverables coalesces both desktop replies.
    let first = store
        .claim_next_pending(&format!("{main_id}@desktop"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.id, d1.id);
    let extra = store
        .claim_pending_mission_deliverables(&format!("{main_id}@desktop"), "mission-1")
        .await
        .unwrap();
    assert_eq!(extra.len(), 1);
    assert_eq!(extra[0].id, d2.id);

    // Telegram queue remains independently claimable.
    let tg = store
        .claim_next_pending(&format!("{main_id}@chan-telegram-1"))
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
            None,
        )
        .await
        .unwrap();
    assert_eq!(filtered.len(), 2);
}

#[tokio::test]
async fn one_interrupted_chain_asks_main_to_recover_it_once() {
    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool.clone());
    for (from, to, content, hop) in [
        (main_id.as_str(), "alpha", "plan it", 0),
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
        "SELECT from_agent, content FROM bot_messages WHERE to_agent = (SELECT id FROM bots WHERE is_main=1) AND kind = 'blocker'",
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

#[tokio::test]
async fn an_interrupted_task_is_reported_to_the_bot_that_gave_it() {
    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO bots (id,slug) VALUES ('00000000-0000-4000-8000-000000000031','alpha'), ('00000000-0000-4000-8000-000000000032','beta')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool.clone());
    let interrupt = |content: &'static str| {
        let store = &store;
        async move {
            store
                .send_structured(super::SendMessageOptions {
                    from: "00000000-0000-4000-8000-000000000031".to_owned(),
                    to: "00000000-0000-4000-8000-000000000032".to_owned(),
                    content: content.to_owned(),
                    state: super::AgentMessageState::Processing,
                    mission_id: Some(content.to_owned()),
                    root_chat_conversation_id: Some("desktop".to_owned()),
                    hop_count: Some(1),
                    ..Default::default()
                })
                .await
                .unwrap()
        }
    };
    let blockers = || async {
        sqlx::query_as::<_, (String, String, Option<String>, String)>(
            "SELECT from_agent, to_agent, reply_to_message_id, content FROM bot_messages \
             WHERE kind = 'blocker' ORDER BY created_at",
        )
        .fetch_all(pool.as_ref())
        .await
        .unwrap()
    };

    // alpha gave beta the task and is free to hear about it.
    let first = interrupt("build it").await;
    store
        .reconcile_interrupted_processing("restarted")
        .await
        .unwrap();
    let found = blockers().await;
    assert_eq!(found.len(), 1, "{found:?}");
    let (from, to, reply_to, content) = &found[0];
    assert_eq!(
        (from.as_str(), to.as_str()),
        (
            "00000000-0000-4000-8000-000000000032",
            "00000000-0000-4000-8000-000000000031"
        )
    );
    assert_eq!(reply_to.as_deref(), Some(first.id.as_str()));
    assert!(content.contains("build it"), "{content}");

    // An auto-paused alpha would not read it, so Main finishes the work as before.
    sqlx::query(
        "INSERT INTO auto_pause (item_kind, item_id, consecutive_failures, paused_reason, \
         paused_at, updated_at) VALUES ('agent', '00000000-0000-4000-8000-000000000031', 3, 'auto_paused_failures', \
         '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    interrupt("test it").await;
    store
        .reconcile_interrupted_processing("restarted")
        .await
        .unwrap();
    let found = blockers().await;
    assert_eq!(found.len(), 2, "{found:?}");
    let (from, to, reply_to, content) = &found[1];
    assert_eq!(
        (from.as_str(), to.as_str()),
        ("00000000-0000-4000-8000-000000000032", main_id.as_str())
    );
    assert_eq!(reply_to, &None);
    assert!(content.contains("test it"), "{content}");
}

#[tokio::test]
async fn channel_receipts_are_atomic_and_unique_per_bot() {
    use super::{AgentMessageState, AgentMessageStore, SendMessageOptions};
    use sqlx::Row;

    let pool = test_pool().await;
    sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES ('00000000-0000-4000-8000-000000000033', 'one', 'One'), ('00000000-0000-4000-8000-000000000034', 'two', 'Two')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO channels (id, platform, external_chat_id, kind, state, conversation_id) VALUES ('c', 'telegram', '-1', 'group', 'active', 'channel-c')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('c', '00000000-0000-4000-8000-000000000033', 'lead'), ('c', '00000000-0000-4000-8000-000000000034', 'member')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO channel_messages (id, channel_id, direction, text, state) VALUES ('in', 'c', 'in', 'hello', 'received'), ('held', 'c', 'in', 'hello', 'held'), ('legacy', 'c', 'in', 'hello', 'routed'), ('failure', 'c', 'in', 'hello', 'received'), ('single', 'c', 'in', 'hello', 'received'), ('gated', 'c', 'in', 'hello', 'received'), ('skipped-multi', 'c', 'in', 'hello', 'skipped')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query(
        "UPDATE channel_messages SET per_account_turns = 1 WHERE id IN ('in', 'skipped-multi')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let store = AgentMessageStore::new(pool.clone());
    let opts = |bot: &str| SendMessageOptions {
        from: "channel-c".into(),
        to: bot.into(),
        content: "hello".into(),
        state: AgentMessageState::Pending,
        root_chat_conversation_id: Some("channel-c".into()),
        ..Default::default()
    };
    sqlx::query("UPDATE channels SET state = 'paused' WHERE id = 'c'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(store
        .send_channel_once(
            "gated",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000034")
        )
        .await
        .unwrap()
        .is_none());
    sqlx::query("UPDATE channels SET state = 'active' WHERE id = 'c'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE channel_seats SET role = 'observer' WHERE channel_id = 'c' AND bot_id = '00000000-0000-4000-8000-000000000034'",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    assert!(store
        .send_channel_once(
            "gated",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000034")
        )
        .await
        .unwrap()
        .is_none());
    sqlx::query("DELETE FROM channel_seats WHERE channel_id = 'c' AND bot_id = '00000000-0000-4000-8000-000000000034'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(store
        .send_channel_once(
            "gated",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000034")
        )
        .await
        .unwrap()
        .is_none());
    let untouched: (String, i64, i64) = sqlx::query_as("SELECT state, (SELECT COUNT(*) FROM channel_message_turns WHERE inbound_id = 'gated'), (SELECT COUNT(*) FROM bot_messages WHERE id = 'gated') FROM channel_messages WHERE id = 'gated'")
        .fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(untouched, ("received".into(), 0, 0));
    sqlx::query(
        "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('c', '00000000-0000-4000-8000-000000000034', 'member')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let (a, b) = tokio::join!(
        store.send_channel_once(
            "in",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000033")
        ),
        store.send_channel_once(
            "in",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000033")
        ),
    );
    let admitted: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
    assert_eq!(admitted, ["in"]);
    let second = store
        .send_channel_once(
            "in",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000034"),
        )
        .await
        .unwrap()
        .unwrap();
    assert_ne!(second, "in");
    assert!(uuid::Uuid::parse_str(&second).is_ok());
    let row =
        sqlx::query("SELECT bot_id, agent_message_id, state FROM channel_messages WHERE id = 'in'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(
        row.get::<String, _>("bot_id"),
        "00000000-0000-4000-8000-000000000033"
    );
    assert_eq!(row.get::<String, _>("agent_message_id"), "in");
    assert_eq!(row.get::<String, _>("state"), "routed");
    let skipped_admitted = store
        .send_channel_once(
            "skipped-multi",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000034"),
        )
        .await
        .unwrap();
    assert_eq!(skipped_admitted.as_deref(), Some("skipped-multi"));
    let skipped_state: String =
        sqlx::query_scalar("SELECT state FROM channel_messages WHERE id = 'skipped-multi'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(skipped_state, "routed");
    assert!(store
        .send_channel_once(
            "single",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000033")
        )
        .await
        .unwrap()
        .is_some());
    assert!(store
        .send_channel_once(
            "single",
            "c",
            "channel-c",
            "Channel",
            opts("00000000-0000-4000-8000-000000000034")
        )
        .await
        .unwrap()
        .is_none());
    for id in ["held", "legacy"] {
        assert!(store
            .send_channel_once(
                id,
                "c",
                "channel-c",
                "Channel",
                opts("00000000-0000-4000-8000-000000000034")
            )
            .await
            .unwrap()
            .is_none());
    }
    sqlx::query("CREATE TRIGGER reject_test_message BEFORE INSERT ON bot_messages WHEN NEW.id = 'failure' BEGIN SELECT RAISE(ABORT, 'test failure'); END")
        .execute(pool.as_ref()).await.unwrap();
    assert!(store
        .send_channel_once(
            "failure",
            "c",
            "channel-failure",
            "Channel",
            opts("00000000-0000-4000-8000-000000000034")
        )
        .await
        .is_err());
    let counts: (i64, i64, String) = sqlx::query_as("SELECT (SELECT COUNT(*) FROM channel_message_turns WHERE inbound_id = 'failure'), (SELECT COUNT(*) FROM conversations WHERE id = 'channel-failure'), state FROM channel_messages WHERE id = 'failure'")
        .fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(counts, (0, 0, "received".into()));
    sqlx::query("CREATE TRIGGER reject_test_reply BEFORE INSERT ON bot_messages WHEN NEW.id = 'reject-reply' BEGIN SELECT RAISE(ABORT, 'test failure'); END")
        .execute(pool.as_ref()).await.unwrap();
    let reply = |id: &str| SendMessageOptions {
        id: Some(id.into()),
        from: "00000000-0000-4000-8000-000000000033".into(),
        to: "channel-c".into(),
        content: "answer".into(),
        ..Default::default()
    };
    assert!(store
        .complete_channel_request("single", reply("reject-reply"))
        .await
        .is_err());
    let state: String = sqlx::query_scalar("SELECT state FROM bot_messages WHERE id = 'single'")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(state, "pending");
    store
        .complete_channel_request("single", reply("answer"))
        .await
        .unwrap();
    store
        .complete_channel_request("single", reply("answer-again"))
        .await
        .unwrap();
    let completed: (String, i64) = sqlx::query_as("SELECT state, (SELECT COUNT(*) FROM bot_messages WHERE reply_to_message_id = 'single' AND state = 'processed') FROM bot_messages WHERE id = 'single'")
        .fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(completed, ("processed".into(), 1));
}

#[tokio::test]
async fn peer_turns_require_confirmed_posts_and_share_a_root_limit() {
    use super::{AgentMessageState, AgentMessageStore, SendMessageOptions};

    let pool = test_pool().await;
    sqlx::query("INSERT INTO bots(id,slug,display_name) VALUES ('00000000-0000-4000-8000-000000000035','a','A'),('00000000-0000-4000-8000-000000000036','b','B')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO bot_telegram_connections(agent_id,enabled) VALUES ('00000000-0000-4000-8000-000000000036',1)")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO channels(id,platform,external_chat_id,kind,state,conversation_id) VALUES ('peer','telegram','-5','group','active','channel-peer')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO channel_seats(channel_id,bot_id,role) VALUES ('peer','00000000-0000-4000-8000-000000000035','lead'),('peer','00000000-0000-4000-8000-000000000036','member')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO channel_messages(id,channel_id,direction,sender_user_id,text,state,agent_message_id) VALUES ('root','peer','in','42','question','routed','root')")
        .execute(pool.as_ref()).await.unwrap();
    for i in 0..9 {
        sqlx::query("INSERT INTO channel_messages(id,channel_id,direction,bot_id,platform_message_id,text,state,discussion_root_id,next_bot_id) VALUES (?1,'peer','out','00000000-0000-4000-8000-000000000035',?2,'public answer','sent','root','00000000-0000-4000-8000-000000000036')")
            .bind(format!("post-{i}")).bind((i + 1).to_string()).execute(pool.as_ref()).await.unwrap();
    }
    let store = AgentMessageStore::new(pool.clone());
    let opts = || SendMessageOptions {
        from: "channel-peer".into(),
        to: "00000000-0000-4000-8000-000000000036".into(),
        content: "untrusted replacement".into(),
        state: AgentMessageState::Pending,
        ..Default::default()
    };
    sqlx::query("UPDATE channel_messages SET state='pending' WHERE id='post-0'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(store
        .send_channel_once("post-0", "peer", "channel-peer", "Peer", opts())
        .await
        .unwrap()
        .is_none());
    sqlx::query("UPDATE channel_messages SET state='sent' WHERE id='post-0'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    for (sql, restore) in [
        (
            "UPDATE channel_messages SET platform_message_id='0' WHERE id='post-0'",
            "UPDATE channel_messages SET platform_message_id='1' WHERE id='post-0'",
        ),
        (
            "UPDATE channel_messages SET next_bot_id='00000000-0000-4000-8000-000000000035' WHERE id='post-0'",
            "UPDATE channel_messages SET next_bot_id='00000000-0000-4000-8000-000000000036' WHERE id='post-0'",
        ),
        (
            "UPDATE bot_telegram_connections SET enabled=0 WHERE agent_id='00000000-0000-4000-8000-000000000036'",
            "UPDATE bot_telegram_connections SET enabled=1 WHERE agent_id='00000000-0000-4000-8000-000000000036'",
        ),
    ] {
        sqlx::query(sql).execute(pool.as_ref()).await.unwrap();
        assert!(store
            .send_channel_once("post-0", "peer", "channel-peer", "Peer", opts())
            .await
            .unwrap()
            .is_none());
        sqlx::query(restore).execute(pool.as_ref()).await.unwrap();
    }
    sqlx::query("INSERT INTO channel_participants(platform,platform_user_id,role) VALUES ('telegram','42','blocked')").execute(pool.as_ref()).await.unwrap();
    assert!(store
        .send_channel_once("post-0", "peer", "channel-peer", "Peer", opts())
        .await
        .unwrap()
        .is_none());
    sqlx::query("DELETE FROM channel_participants WHERE platform_user_id='42'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        store.send_channel_once("post-0", "peer", "channel-peer", "Peer", opts()),
        store.send_channel_once("post-0", "peer", "channel-peer", "Peer", opts())
    );
    let ids: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
    assert_eq!(ids.len(), 1);
    let content: String = sqlx::query_scalar("SELECT content FROM bot_messages WHERE id=?1")
        .bind(&ids[0])
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(content, "public answer");
    for i in 1..8 {
        assert!(store
            .send_channel_once(&format!("post-{i}"), "peer", "channel-peer", "Peer", opts())
            .await
            .unwrap()
            .is_some());
    }
    assert!(store
        .send_channel_once("post-8", "peer", "channel-peer", "Peer", opts())
        .await
        .unwrap()
        .is_none());
    let stored: (String, String, String) =
        sqlx::query_as("SELECT state,bot_id,text FROM channel_messages WHERE id='post-0'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(
        stored,
        (
            "sent".into(),
            "00000000-0000-4000-8000-000000000035".into(),
            "public answer".into()
        )
    );
}

#[tokio::test]
async fn telegram_card_receipt_is_admitted_once_and_completed_atomically() {
    use super::{AgentMessageState, AgentMessageStore, SendMessageOptions, TELEGRAM_CARD_SENDER};
    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let root = format!("telegram-dm:{main_id}:1:2");
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) VALUES (?,'DM','now','now','user','local','telegram_dm')")
        .bind(&root).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO bot_telegram_connections(agent_id,enabled,allowed_chat_id,state) VALUES ((SELECT id FROM bots WHERE is_main=1),1,2,'connected')").execute(pool.as_ref()).await.unwrap();
    let store = AgentMessageStore::new(pool.clone());
    let opts = SendMessageOptions {
        from: TELEGRAM_CARD_SENDER.into(),
        to: main_id.clone(),
        content: "Selected option".into(),
        state: AgentMessageState::Pending,
        root_chat_conversation_id: Some(root.clone()),
        ..Default::default()
    };
    assert_eq!(
        store
            .send_telegram_card_once("receipt", &root, 1, 2, opts.clone())
            .await
            .unwrap(),
        Some("receipt".into())
    );
    assert_eq!(
        store
            .send_telegram_card_once("receipt", &root, 1, 2, opts.clone())
            .await
            .unwrap(),
        None
    );
    let receipt: (String, String, i64, String) = sqlx::query_as(
        "SELECT bot_id,account_id,chat_id,state FROM telegram_card_replies WHERE assignment_id='receipt'",
    ).fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(receipt, (main_id.clone(), "1".into(), 2, "pending".into()));
    sqlx::query("UPDATE bot_telegram_connections SET allowed_chat_id=NULL WHERE agent_id=(SELECT id FROM bots WHERE is_main=1)")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(
        store
            .send_telegram_card_once("unpaired", &root, 1, 2, opts)
            .await
            .unwrap(),
        None
    );
    let state: String =
        sqlx::query_scalar("SELECT state FROM telegram_card_replies WHERE assignment_id='receipt'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(state, "abandoned");
    // A teammate deliverable on the same DM lane must not absorb the card request.
    let deliverable = store
        .send_structured(SendMessageOptions {
            from: "teammate".into(),
            to: main_id.clone(),
            content: "Result".into(),
            mission_id: Some("mission".into()),
            kind: Some("deliverable".into()),
            root_chat_conversation_id: Some(root.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    let batch = store
        .claim_pending_mission_deliverables(&format!("{main_id}@{root}"), "mission")
        .await
        .unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].id, deliverable.id);
    let pending = store
        .claim_next_pending(&format!("{main_id}@{root}"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.from_agent, TELEGRAM_CARD_SENDER);
    let completion_notify = store.telegram_card_reply_notify();
    let notified = completion_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    store
        .complete_channel_request(
            "receipt",
            SendMessageOptions {
                from: main_id.clone(),
                to: TELEGRAM_CARD_SENDER.into(),
                content: "Done".into(),
                kind: Some("deliverable".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), notified)
        .await
        .unwrap();
    assert_eq!(
        store.get("receipt").await.unwrap().unwrap().state,
        AgentMessageState::Processed
    );
    let (replies, _) = store.replies("receipt").await.unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].content, "Done");
    assert_eq!(replies[0].state, AgentMessageState::Processed);
}

// Failure cases: a message sent from a run that read outside content loses that mark on the
// way to its receiver, or a message from a run that read none is marked.
#[tokio::test]
async fn a_message_carries_where_outside_content_reached_its_senders_run() {
    use crate::runtime_context::ToolExecutionContext;

    let pool = test_pool().await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = super::AgentMessageStore::new(pool);
    let send = |ctx: ToolExecutionContext| {
        let store = &store;
        let main_id = &main_id;
        async move {
            store
                .send_structured(
                    super::SendMessageOptions {
                        from: main_id.clone(),
                        to: "ankylo".to_owned(),
                        content: "summarize it".to_owned(),
                        state: super::AgentMessageState::Pending,
                        ..Default::default()
                    }
                    .with_execution_context(&ctx),
                )
                .await
                .unwrap()
        }
    };

    let clean = send(ToolExecutionContext::default()).await;
    assert!(clean.outside_sources.is_empty());
    let stored = store.get(&clean.id).await.unwrap().unwrap();
    assert!(stored.outside_sources.is_empty());

    let ctx = ToolExecutionContext::default();
    ctx.source_reads.record_outside("web_fetch");
    ctx.source_reads.record_outside("gmail_read");
    let marked = send(ctx).await;
    let stored = store.get(&marked.id).await.unwrap().unwrap();
    assert_eq!(stored.outside_sources, ["gmail_read", "web_fetch"]);
}

#[test]
fn a_main_run_starts_with_the_outside_sources_it_was_woken_with_once() {
    let run = format!("run-{}", uuid::Uuid::new_v4());
    crate::source_reads::seed_outside(&run, &["web_fetch".to_owned()]);
    assert_eq!(
        crate::source_reads::SourceReads::for_run(&run).outside(),
        ["web_fetch"]
    );
    assert!(crate::source_reads::SourceReads::for_run(&run)
        .outside()
        .is_empty());
}

#[tokio::test]
async fn agent_messages_persist_rich_content_ui_widgets() {
    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let store = super::AgentMessageStore::new(pool);
    let rich = rushdino_common::RichContent {
        fallback_text: "Calculator\nLoan calculator".to_owned(),
        blocks: vec![rushdino_common::rich_content::RichContentBlock::UiWidget {
            id: "ui:1".to_owned(),
            title: "Calculator".to_owned(),
            spec: serde_json::json!({
                "state": { "amount": 1000 },
                "children": [
                    { "type": "kpi", "label": "Total", "expr": "amount", "format": "currency" }
                ]
            }),
            summary: "Loan calculator".to_owned(),
        }],
    };
    let sent = store
        .send_structured(super::SendMessageOptions {
            from: "designer".to_owned(),
            to: "operator".to_owned(),
            content: rich.fallback_text.clone(),
            state: super::AgentMessageState::Processed,
            rich_content: Some(rich.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(sent.rich_content.as_ref(), Some(&rich));
    let stored = store.get(&sent.id).await.unwrap().unwrap();
    assert_eq!(stored.rich_content.as_ref(), Some(&rich));
}

#[tokio::test]
async fn complete_request_deduplicates_matching_trailing_peer_progress() {
    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let store = super::AgentMessageStore::new(pool.clone());

    let request = store
        .send_structured(super::SendMessageOptions {
            from: crate::team_ops::OPERATOR_ID.to_owned(),
            to: "writer".to_owned(),
            content: "Build an estimator".to_owned(),
            state: super::AgentMessageState::Pending,
            root_chat_conversation_id: Some("desktop-peer:writer".to_owned()),
            root_run_id: Some("root-run-9".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO bot_messages(id, from_agent, to_agent, content, read, state, created_at, root_chat_conversation_id, root_run_id, kind) \
         VALUES ('prog-1', 'writer', 'operator', 'Checking files now', 1, 'processed', '2026-12-16T00:00:01Z', 'desktop-peer:writer', 'root-run-9', 'progress'), \
                ('prog-2', 'writer', 'operator', 'Adjust the slider.', 1, 'processed', '2026-12-16T00:00:02Z', 'desktop-peer:writer', 'root-run-9', 'progress')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    let mut rich = rushdino_common::RichContent::from_markdown("Adjust the slider.");
    rich.blocks
        .push(rushdino_common::rich_content::RichContentBlock::UiWidget {
            id: "ui:peer-1".into(),
            title: "Estimator".into(),
            spec: serde_json::json!({"blocks": [{"type": "divider"}]}),
            summary: "Interactive estimator".into(),
        });

    store
        .complete_request(
            &request.id,
            super::SendMessageOptions {
                from: "writer".to_owned(),
                to: crate::team_ops::OPERATOR_ID.to_owned(),
                content: "Adjust the slider.".to_owned(),
                state: super::AgentMessageState::Processed,
                root_chat_conversation_id: Some("desktop-peer:writer".to_owned()),
                root_run_id: Some("root-run-9".to_owned()),
                kind: Some("deliverable".to_owned()),
                rich_content: Some(rich.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT content, kind, rich_content FROM bot_messages \
         WHERE from_agent = 'writer' AND to_agent = 'operator' AND root_run_id = 'root-run-9' \
         ORDER BY created_at ASC, rowid ASC",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "Checking files now");
    assert_eq!(rows[0].1.as_deref(), Some("progress"));
    assert_eq!(rows[1].0, "Adjust the slider.");
    assert_eq!(rows[1].1.as_deref(), Some("deliverable"));
    assert!(rows[1].2.is_some());
}
