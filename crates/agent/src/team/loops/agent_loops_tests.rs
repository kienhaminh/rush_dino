use chrono::{TimeZone, Utc};

use super::*;
use crate::team_ops::{create_agent, PersistTeammateInput};

async fn test_pool() -> Arc<SqlitePool> {
    Arc::new(rushdino_common::test_db::memory_pool().await.unwrap())
}

fn seed_agent(dir: &std::path::Path, name: &str, inbox_enabled: bool) -> AgentManager {
    let manager = AgentManager::new(dir.to_owned());
    create_agent(
        &manager,
        PersistTeammateInput {
            name: name.to_owned(),
            description: Some(format!("{name} specialist")),
            system_prompt: Some("Check your work.".to_owned()),
            inbox_enabled: Some(inbox_enabled),
            ..Default::default()
        },
    )
    .unwrap();
    manager
}

#[test]
fn cron_schedule_computes_next_utc_occurrence_and_rejects_invalid_expressions() {
    let base = Utc.with_ymd_and_hms(2026, 11, 25, 10, 14, 30).unwrap();
    let every_15 = CronSchedule::parse("*/15 * * * *").unwrap();
    assert_eq!(
        every_15.next_after(base),
        Utc.with_ymd_and_hms(2026, 11, 25, 10, 15, 0).unwrap()
    );

    let daily = CronSchedule::parse("30 9 * * *").unwrap();
    assert_eq!(
        daily.next_after(base),
        Utc.with_ymd_and_hms(2026, 11, 26, 9, 30, 0).unwrap()
    );

    for bad in ["* * *", "60 * * * *", "* 25 * * *", "* * * * */0", ""] {
        assert!(CronSchedule::parse(bad).is_err(), "{bad:?}");
    }
}

#[tokio::test]
async fn dispatch_due_enqueues_messages_and_skips_auto_paused_agents() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    let manager = seed_agent(dir.path(), "scout", true);
    let message_store = AgentMessageStore::new(pool.clone());
    let auto_pause = AutoPause::new(pool.as_ref().clone(), 1);
    let store = AgentLoopStore::new(pool.clone());

    let t0 = Utc.with_ymd_and_hms(2026, 11, 25, 12, 0, 0).unwrap();
    let created = store
        .create(
            &manager,
            CreateAgentLoopInput {
                agent_id: "scout".to_owned(),
                name: "Hourly scan".to_owned(),
                prompt: "Check latest updates".to_owned(),
                interval_secs: Some(900),
                cron_expr: None,
                enabled: Some(true),
                model_tier: None,
                timezone: None,
                quiet_if_empty: None,
                ..Default::default()
            },
            t0,
        )
        .await
        .unwrap();
    assert_eq!(created.next_run_at.as_deref(), Some("2026-11-25T12:15:00Z"));

    // Before due time: dispatches nothing.
    let count = store
        .dispatch_due(
            &manager,
            &message_store,
            &auto_pause,
            None,
            t0 + Duration::seconds(30),
        )
        .await
        .unwrap();
    assert_eq!(count, 0);

    // At due time: dispatches one inbox message and advances next_run_at.
    let t1 = t0 + Duration::seconds(900);
    let count = store
        .dispatch_due(&manager, &message_store, &auto_pause, None, t1)
        .await
        .unwrap();
    assert_eq!(count, 1);

    let inbox = message_store.inbox(&created.agent_id, false).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert!(inbox[0].content.contains("Check latest updates"));
    assert_eq!(inbox[0].state, AgentMessageState::Pending);

    let after = store.get(&created.id).await.unwrap().unwrap();
    assert_eq!(after.last_status.as_deref(), Some("dispatched"));
    assert_eq!(after.last_message_id.as_deref(), Some(inbox[0].id.as_str()));
    assert_eq!(after.next_run_at.as_deref(), Some("2026-11-25T12:30:00Z"));

    // Pause scout: due tick skips without enqueueing, and manual run_now returns Halted.
    auto_pause
        .record_failure(ItemKind::Agent, &created.agent_id, "run-err")
        .await
        .unwrap();
    let t2 = t1 + Duration::seconds(900);
    let count_paused = store
        .dispatch_due(&manager, &message_store, &auto_pause, None, t2)
        .await
        .unwrap();
    assert_eq!(count_paused, 0);
    assert_eq!(
        message_store
            .inbox(&created.agent_id, false)
            .await
            .unwrap()
            .len(),
        1
    );
    let paused_loop = store.get(&created.id).await.unwrap().unwrap();
    assert_eq!(paused_loop.last_status.as_deref(), Some("skipped_paused"));

    let manual_err = store
        .run_now(&created.id, &manager, &message_store, &auto_pause, None, t2)
        .await
        .unwrap_err();
    assert!(
        matches!(
            manual_err,
            AppError::Halted(rushdino_common::HaltReason::AgentPaused, _)
        ),
        "{manual_err:?}"
    );

    // Run history records start & completion outcome synced by message id.
    let runs_before = store.list_runs(&created.id, 10).await.unwrap();
    assert_eq!(runs_before.len(), 1);
    assert_eq!(runs_before[0].status, "dispatched");
    store
        .finish_run_by_message(
            &created.id,
            &inbox[0].id,
            "completed",
            Some("All clear"),
            None,
            t2,
        )
        .await
        .unwrap();
    let runs_after = store.list_runs(&created.id, 10).await.unwrap();
    assert_eq!(runs_after[0].status, "completed");
    assert_eq!(runs_after[0].summary.as_deref(), Some("All clear"));
    let updated_loop = store.get(&created.id).await.unwrap().unwrap();
    assert_eq!(updated_loop.last_status.as_deref(), Some("completed"));
}

#[test]
fn quiet_reply_detection_and_local_cron_monotonic() {
    assert!(super::is_quiet_reply("[NO_UPDATE]"));
    assert!(super::is_quiet_reply("  `[no_update]`  "));
    assert!(super::is_quiet_reply("NO_UPDATE"));
    assert!(super::is_quiet_reply("   "));
    assert!(!super::is_quiet_reply("3 new PRs need review."));

    let cron = CronSchedule::parse("* * * * *").unwrap();
    let now = DateTime::parse_from_rfc3339("2026-11-01T08:30:15Z")
        .unwrap()
        .with_timezone(&Utc);
    assert!(cron.next_after_local(now) > now);
}

#[tokio::test]
async fn main_loop_ignores_auto_pause_and_skips_when_over_budget() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    let manager = AgentManager::with_pool(pool.clone(), dir.path().to_owned());
    manager.hydrate().await.unwrap();
    let main = manager.get_main().id;
    let message_store = AgentMessageStore::new(pool.clone());
    let auto_pause = AutoPause::new(pool.as_ref().clone(), 1);
    let store = AgentLoopStore::new(pool.clone());

    for i in 0..8 {
        let _ = auto_pause
            .record_failure(ItemKind::Agent, &main, &format!("r-{i}"))
            .await
            .unwrap();
    }
    assert!(auto_pause.is_paused(ItemKind::Agent, &main).await.unwrap());

    let now = DateTime::parse_from_rfc3339("2026-11-26T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let created = store
        .create(
            &manager,
            CreateAgentLoopInput {
                agent_id: "main".to_owned(),
                name: "Morning brief".to_owned(),
                prompt: "Summarize overnight changes.".to_owned(),
                interval_secs: Some(3600),
                cron_expr: None,
                enabled: Some(true),
                model_tier: Some("fast".to_owned()),
                timezone: None,
                quiet_if_empty: Some(true),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();

    // Main's routine must still dispatch even if auto_pause has a stale record for `main`.
    let (_loop, msg) = store
        .run_now(
            &created.id,
            &manager,
            &message_store,
            &auto_pause,
            None,
            now,
        )
        .await
        .unwrap();
    assert_eq!(msg.to_agent, main);
    assert_eq!(msg.assignment_tier.as_deref(), None);

    // Spend budget enforcement skips due dispatch with `skipped_budget`.
    let safety = crate::safety::Safety::load(pool.as_ref().clone(), 1)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO service_usage (service, operation, estimated_cost_usd, created_at) \
         VALUES ('test', 'op', 5.0, ?1)",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(pool.as_ref())
    .await
    .unwrap();
    safety.set_limits(rushdino_common::config::LimitsConfig {
        daily_budget_usd: Some(1.0),
        ..Default::default()
    });
    let mut due_loop = store.get(&created.id).await.unwrap().unwrap();
    due_loop.next_run_at = Some(now.to_rfc3339());
    sqlx::query("UPDATE agent_loops SET next_run_at = ?1 WHERE id = ?2")
        .bind(&due_loop.next_run_at)
        .bind(&due_loop.id)
        .execute(pool.as_ref())
        .await
        .unwrap();

    let dispatched = store
        .dispatch_due_with_safety(&manager, &message_store, &safety, None, now)
        .await
        .unwrap();
    assert_eq!(dispatched, 0);
    let after = store.get(&created.id).await.unwrap().unwrap();
    assert_eq!(after.last_status.as_deref(), Some("skipped_budget"));
}

#[test]
fn routines_run_at_most_every_15_minutes() {
    use super::schedule::{stored_schedule, validate_schedule};

    assert!(validate_schedule(Some(899), None).is_err());
    assert!(validate_schedule(Some(900), None).is_ok());
    for fast in [
        "*/5 * * * *",
        "0,10 * * * *",
        "* 9 * * *",
        // 10:50 then 11:00.
        "0,50 10,11 * * *",
        // 23:55 then 00:05 the next day.
        "5,55 0,23 * * *",
    ] {
        let err = validate_schedule(None, Some(fast)).unwrap_err();
        assert!(
            err.to_string().contains("every 15 minutes"),
            "{fast}: {err}"
        );
    }
    for ok in [
        "*/15 * * * *",
        "0 * * * *",
        "0,50 9 * * *",
        "0 9 * * 1-5",
        "0,30 9-17 * * *",
    ] {
        assert!(validate_schedule(None, Some(ok)).is_ok(), "{ok}");
    }

    // A routine saved before the floor still runs, at the floor.
    let at = Utc.with_ymd_and_hms(2026, 11, 25, 12, 0, 2).unwrap();
    let legacy = stored_schedule(Some(60), None).unwrap();
    assert_eq!(
        legacy.next_after_in_tz(at, None),
        at + Duration::seconds(900)
    );
    let legacy_cron = stored_schedule(None, Some("*/5 * * * *")).unwrap();
    assert_eq!(
        legacy_cron.next_after_in_tz(at, None),
        Utc.with_ymd_and_hms(2026, 11, 25, 12, 15, 0).unwrap()
    );
    // A schedule at the floor is not pushed back by a slow run.
    let quarter = stored_schedule(None, Some("*/15 * * * *")).unwrap();
    assert_eq!(
        quarter.next_after_in_tz(at + Duration::seconds(90), None),
        Utc.with_ymd_and_hms(2026, 11, 25, 12, 15, 0).unwrap()
    );
}

#[tokio::test]
async fn at_most_20_routines_are_on_and_old_fast_ones_keep_working() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    let manager = seed_agent(dir.path(), "scout", true);
    let store = AgentLoopStore::new(pool.clone());
    let now = Utc.with_ymd_and_hms(2026, 11, 25, 12, 0, 0).unwrap();
    let input = |name: String, enabled: bool| CreateAgentLoopInput {
        agent_id: "scout".to_owned(),
        name,
        prompt: "Check".to_owned(),
        interval_secs: Some(3600),
        cron_expr: None,
        enabled: Some(enabled),
        model_tier: None,
        timezone: None,
        quiet_if_empty: None,
        ..Default::default()
    };
    let mut first = None;
    for i in 0..20 {
        let created = store
            .create(&manager, input(format!("r{i}"), true), now)
            .await
            .unwrap();
        first.get_or_insert(created.id);
    }
    let err = store
        .create(&manager, input("one too many".to_owned(), true), now)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AppError::Validation(m) if m.contains("at most 20")),
        "{err:?}"
    );
    let off = store
        .create(&manager, input("off".to_owned(), false), now)
        .await
        .unwrap();
    let enable = || UpdateAgentLoopInput {
        enabled: Some(true),
        ..Default::default()
    };
    assert!(store.update(&off.id, enable(), now).await.is_err());
    store
        .update(
            first.as_deref().unwrap(),
            UpdateAgentLoopInput {
                enabled: Some(false),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    assert!(store.update(&off.id, enable(), now).await.unwrap().enabled);

    // A routine saved every minute before the floor: edits that keep its schedule work, a new
    // schedule must meet the floor.
    sqlx::query("UPDATE agent_loops SET interval_secs = 60 WHERE id = ?1")
        .bind(&off.id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let renamed = store
        .update(
            &off.id,
            UpdateAgentLoopInput {
                name: Some("Renamed".to_owned()),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    assert_eq!(renamed.name, "Renamed");
    assert!(store
        .update(
            &off.id,
            UpdateAgentLoopInput {
                interval_secs: Some(Some(120)),
                ..Default::default()
            },
            now,
        )
        .await
        .is_err());
}

#[test]
fn quiet_reply_recognizes_watch_mode_tokens() {
    for token in [
        "[NO_UPDATE]",
        "NO_UPDATE",
        "[NO_REPLY]",
        "no_reply",
        "[quiet]",
        "  `[QUIET]`  ",
        "",
    ] {
        assert!(is_quiet_reply(token), "expected quiet for {token:?}");
    }
    assert!(!is_quiet_reply("Deploy finished; p95 dropped to 240ms."));
}

#[tokio::test]
async fn one_shot_checkin_dispatches_once_auto_disables_and_enforces_caps() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    let manager = seed_agent(dir.path(), "scout", true);
    let message_store = AgentMessageStore::new(pool.clone());
    let auto_pause = AutoPause::new(pool.as_ref().clone(), 1);
    let store = AgentLoopStore::new(pool.clone());
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 9, 0, 0).unwrap();

    sqlx::query(
        "INSERT INTO conversations (id, title, owner_id, kind, source, created_at, updated_at) \
         VALUES ('chat-1', 'Chat', 'local', 'user', 'desktop', ?1, ?1)",
    )
    .bind(now.to_rfc3339())
    .execute(pool.as_ref())
    .await
    .unwrap();

    let first = store
        .create_with_origin(
            &manager,
            CreateAgentLoopInput {
                agent_id: "scout".to_owned(),
                name: "Verify deploy".to_owned(),
                prompt: "Check checkout latency after rollout".to_owned(),
                schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
                after_seconds: Some(900),
                max_rearms: Some(1),
                ..Default::default()
            },
            now,
            Some("chat-1"),
        )
        .await
        .unwrap();
    assert_eq!(first.schedule_kind, SCHEDULE_KIND_ONCE);
    assert_eq!(first.delivery_mode, DELIVERY_MODE_SAME_THREAD);
    assert!(first.quiet_if_empty);
    assert_eq!(first.next_run_at.as_deref(), Some("2026-12-21T09:15:00Z"));

    // Dispatching at due time fires once and disables the check-in atomically.
    let due = now + Duration::seconds(900);
    let fired = store
        .dispatch_due(&manager, &message_store, &auto_pause, None, due)
        .await
        .unwrap();
    assert_eq!(fired, 1);
    let after = store.get(&first.id).await.unwrap().unwrap();
    assert!(!after.enabled);
    assert!(after.next_run_at.is_none());

    // Subsequent tick does not re-dispatch.
    let fired_again = store
        .dispatch_due(
            &manager,
            &message_store,
            &auto_pause,
            None,
            due + Duration::seconds(600),
        )
        .await
        .unwrap();
    assert_eq!(fired_again, 0);

    // Chaining respects max_rearms = 1.
    let child = store
        .create_with_origin(
            &manager,
            CreateAgentLoopInput {
                agent_id: "scout".to_owned(),
                name: "Verify deploy retry".to_owned(),
                prompt: "Check again".to_owned(),
                schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
                after_seconds: Some(600),
                parent_loop_id: Some(first.id.clone()),
                ..Default::default()
            },
            due,
            Some("chat-1"),
        )
        .await
        .unwrap();
    assert_eq!(child.rearm_count, 1);
    let err = store
        .create_with_origin(
            &manager,
            CreateAgentLoopInput {
                agent_id: "scout".to_owned(),
                name: "Verify deploy retry 2".to_owned(),
                prompt: "Check again".to_owned(),
                schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
                after_seconds: Some(600),
                parent_loop_id: Some(child.id.clone()),
                ..Default::default()
            },
            due,
            Some("chat-1"),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("re-arm limit"), "{err}");

    // Per-chat cap (3 active one-shots).
    for i in 0..2 {
        store
            .create_with_origin(
                &manager,
                CreateAgentLoopInput {
                    agent_id: "scout".to_owned(),
                    name: format!("extra-{i}"),
                    prompt: "Check".to_owned(),
                    schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
                    after_seconds: Some(600),
                    ..Default::default()
                },
                due,
                Some("chat-1"),
            )
            .await
            .unwrap();
    }
    assert!(store
        .create_with_origin(
            &manager,
            CreateAgentLoopInput {
                agent_id: "scout".to_owned(),
                name: "over-cap".to_owned(),
                prompt: "Check".to_owned(),
                schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
                after_seconds: Some(600),
                ..Default::default()
            },
            due,
            Some("chat-1"),
        )
        .await
        .is_err());
}

#[tokio::test]
async fn prepare_routine_execution_loads_live_playbook_and_fails_when_missing() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    let manager = seed_agent(dir.path(), "scout", true);
    let skills_dir = dir.path().join("skills");
    std::fs::create_dir_all(skills_dir.join("morning-brief")).unwrap();
    std::fs::write(
        skills_dir.join("morning-brief/SKILL.md"),
        "---\nname: morning-brief\ndescription: Daily brief\nmetadata:\n  playbook: \"true\"\n  default_schedule: \"30 7 * * 1-5\"\n---\n\nSummarize the day.\n",
    )
    .unwrap();
    let skills = crate::skill_manager::SkillManager::new(skills_dir.clone());
    let store = AgentLoopStore::new(pool.clone());
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 9, 0, 0).unwrap();

    sqlx::query(
        "INSERT INTO conversations (id, title, owner_id, kind, source, created_at, updated_at) \
         VALUES ('chat-p', 'Chat', 'local', 'user', 'desktop', ?1, ?1)",
    )
    .bind(now.to_rfc3339())
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages (id, conversation_id, role, content, created_at) \
         VALUES ('m1', 'chat-p', 'user', 'Rolling out fix now', ?1)",
    )
    .bind(now.to_rfc3339())
    .execute(pool.as_ref())
    .await
    .unwrap();

    let created = store
        .create_with_origin(
            &manager,
            CreateAgentLoopInput {
                agent_id: "scout".to_owned(),
                name: "Brief".to_owned(),
                prompt: String::new(),
                schedule_kind: Some(SCHEDULE_KIND_RECURRING.to_owned()),
                delivery_mode: Some(DELIVERY_MODE_SAME_THREAD.to_owned()),
                skill_name: Some("morning-brief".to_owned()),
                playbook_settings: Some(serde_json::json!({ "maxBullets": 5 })),
                cron_expr: Some("30 7 * * 1-5".to_owned()),
                ..Default::default()
            },
            now,
            Some("chat-p"),
        )
        .await
        .unwrap();

    let prepared = prepare_routine_execution(pool.as_ref(), &skills, &created.id)
        .await
        .unwrap();
    assert_eq!(prepared.selected_skills.len(), 1);
    assert_eq!(prepared.selected_skills[0].name, "morning-brief");
    assert_eq!(prepared.ephemeral_messages.len(), 2);
    assert!(prepared
        .ephemeral_messages
        .iter()
        .all(|m| m.is_ephemeral == Some(true)));
    assert!(prepared.ephemeral_messages[0]
        .content
        .contains("maxBullets"));
    assert!(prepared.ephemeral_messages[1]
        .content
        .contains("Rolling out fix now"));

    // Deleting the bound skill causes preparation to fail closed.
    std::fs::remove_file(skills_dir.join("morning-brief/SKILL.md")).unwrap();
    let err = prepare_routine_execution(pool.as_ref(), &skills, &created.id)
        .await
        .err()
        .expect("missing playbook skill must fail");
    assert!(err.to_string().contains("unavailable or disabled"), "{err}");
}

#[tokio::test]
async fn channel_watch_mode_allows_only_bounded_one_shot_checkins() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    let manager = seed_agent(dir.path(), "scout", true);
    let scout_id = manager.resolve("scout").unwrap();
    let store = AgentLoopStore::new(pool.clone());
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "INSERT INTO channels (id, platform, external_chat_id, external_thread_id, kind, title, state, conversation_id, created_at, updated_at) \
         VALUES ('chan-1', 'telegram', '123', '', 'group', 'Ops', 'active', 'channel-chan-1', ?1, ?1)",
    )
    .bind(&now)
    .execute(pool.as_ref())
    .await
    .unwrap();

    let ctx = crate::tool_contract::ToolContext {
        actor_id: scout_id.clone(),
        conversation_id: Some("channel-chan-1".to_owned()),
        ..Default::default()
    };
    let routines = BotRoutines::for_turn(&store, &manager, &ctx);

    // Recurring routine is forbidden in outside channels.
    assert!(routines
        .create(NewRoutine {
            agent_id: None,
            name: Some("Loop".to_owned()),
            prompt: Some("Spam".to_owned()),
            schedule_kind: Some(SCHEDULE_KIND_RECURRING.to_owned()),
            run_at: None,
            after_seconds: None,
            delivery_mode: None,
            skill_name: None,
            playbook_settings: None,
            parent_loop_id: None,
            max_rearms: None,
            goal: None,
            interval_secs: Some(900),
            cron_expr: None,
            enabled: Some(true),
            model_tier: None,
            timezone: None,
            quiet_if_empty: None,
        })
        .await
        .is_err());

    // Bounded one-shot check-in < 5m is rejected.
    assert!(routines
        .create(NewRoutine {
            agent_id: None,
            name: Some("Too soon".to_owned()),
            prompt: Some("Check".to_owned()),
            schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
            run_at: None,
            after_seconds: Some(120),
            delivery_mode: None,
            skill_name: None,
            playbook_settings: None,
            parent_loop_id: None,
            max_rearms: None,
            goal: None,
            interval_secs: None,
            cron_expr: None,
            enabled: Some(true),
            model_tier: None,
            timezone: None,
            quiet_if_empty: None,
        })
        .await
        .is_err());

    // Valid bounded one-shot check-in succeeds and locks same_thread + quiet.
    let created = routines
        .create(NewRoutine {
            agent_id: None,
            name: Some("Check deploy".to_owned()),
            prompt: Some("Check latency".to_owned()),
            schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
            run_at: None,
            after_seconds: Some(600),
            delivery_mode: Some(DELIVERY_MODE_NEW_THREAD.to_owned()),
            skill_name: None,
            playbook_settings: None,
            parent_loop_id: None,
            max_rearms: Some(3),
            goal: None,
            interval_secs: None,
            cron_expr: None,
            enabled: Some(true),
            model_tier: None,
            timezone: None,
            quiet_if_empty: Some(false),
        })
        .await
        .unwrap();
    assert_eq!(created.delivery_mode, DELIVERY_MODE_SAME_THREAD);
    assert!(created.quiet_if_empty);
    assert_eq!(created.max_rearms, 1);
    assert_eq!(created.origin_chat_id.as_deref(), Some("channel-chan-1"));

    // Second concurrent check-in for the same bot+channel is rejected.
    assert!(routines
        .create(NewRoutine {
            agent_id: None,
            name: Some("Second".to_owned()),
            prompt: Some("Check again".to_owned()),
            schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
            run_at: None,
            after_seconds: Some(600),
            delivery_mode: None,
            skill_name: None,
            playbook_settings: None,
            parent_loop_id: None,
            max_rearms: None,
            goal: None,
            interval_secs: None,
            cron_expr: None,
            enabled: Some(true),
            model_tier: None,
            timezone: None,
            quiet_if_empty: None,
        })
        .await
        .is_err());

    // Update and delete remain forbidden from outside channels.
    assert!(routines
        .update(Some(created.id.clone()), UpdateAgentLoopInput::default())
        .await
        .is_err());
    assert!(routines.delete(Some(created.id)).await.is_err());
}

#[tokio::test]
async fn goal_loops_enforce_budget_expiry_scope_and_prevent_peer_escalation() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    let manager = seed_agent(dir.path(), "builder", true);
    let builder_id = manager.resolve("builder").unwrap();
    let main_id = manager.get_main().id;
    let store = AgentLoopStore::new(pool.clone());
    let messages = AgentMessageStore::new(pool.clone());
    let auto_pause = AutoPause::new(pool.as_ref().clone(), 1);
    let now = Utc::now();

    // Goals cannot be created as one-shot loops.
    assert!(store
        .create(
            &manager,
            CreateAgentLoopInput {
                agent_id: builder_id.clone(),
                name: "Bad goal".to_owned(),
                schedule_kind: Some(SCHEDULE_KIND_ONCE.to_owned()),
                after_seconds: Some(600),
                goal: Some(CreateAgentLoopGoalInput {
                    desired_outcome: "Finish X".to_owned(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            now,
        )
        .await
        .is_err());

    // Valid goal defaults to recurring hourly, quiet_if_empty = true.
    let goal_a = store
        .create(
            &manager,
            CreateAgentLoopInput {
                agent_id: builder_id.clone(),
                name: "CI green".to_owned(),
                goal: Some(CreateAgentLoopGoalInput {
                    desired_outcome: "CI stays green".to_owned(),
                    completion_criteria: Some("3 consecutive green runs".to_owned()),
                    next_step: Some("Check latest workflow".to_owned()),
                    max_checks: Some(2),
                    expires_at: None,
                }),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();
    assert_eq!(goal_a.schedule_kind, SCHEDULE_KIND_RECURRING);
    assert!(goal_a.quiet_if_empty);
    assert_eq!(goal_a.interval_secs, Some(3600));
    assert_eq!(goal_a.goal.as_ref().unwrap().checks_done, 0);
    assert_eq!(goal_a.goal.as_ref().unwrap().max_checks, 2);

    let goal_b = store
        .create(
            &manager,
            CreateAgentLoopInput {
                agent_id: builder_id.clone(),
                name: "Other goal".to_owned(),
                goal: Some(CreateAgentLoopGoalInput {
                    desired_outcome: "Other outcome".to_owned(),
                    max_checks: Some(5),
                    ..Default::default()
                }),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap();

    // Background goal turn is locked strictly to ctx.loop_id.
    let running_ctx = crate::runtime_context::ToolExecutionContext {
        actor_id: builder_id.clone(),
        actor_is_main: false,
        turn: crate::caller::Turn::Agent,
        loop_id: Some(goal_a.id.clone()),
        ..Default::default()
    };
    let scoped = BotRoutines::for_turn(&store, &manager, &running_ctx);
    assert!(scoped
        .update_goal(Some(goal_b.id.clone()), Some("hijack"), None)
        .await
        .is_err());
    assert!(scoped
        .complete_goal(Some(goal_b.id.clone()), Some("hijack"))
        .await
        .is_err());
    let updated = scoped
        .update_goal(None, Some("1/3 green"), Some("Recheck"))
        .await
        .unwrap();
    assert_eq!(updated.checks_done, 0);
    assert_eq!(updated.current_state.as_deref(), Some("1/3 green"));

    // Peer bot cannot create a goal owned by Main.
    let peer_ctx = crate::runtime_context::ToolExecutionContext {
        actor_id: builder_id.clone(),
        actor_is_main: false,
        turn: crate::caller::Turn::Agent,
        ..Default::default()
    };
    let peer_routines = BotRoutines::for_turn(&store, &manager, &peer_ctx);
    assert!(peer_routines
        .create(NewRoutine {
            agent_id: Some(main_id),
            name: Some("Escalate".to_owned()),
            prompt: None,
            schedule_kind: None,
            run_at: None,
            after_seconds: None,
            delivery_mode: None,
            skill_name: None,
            playbook_settings: None,
            parent_loop_id: None,
            max_rearms: None,
            goal: Some(CreateAgentLoopGoalInput {
                desired_outcome: "Run as main".to_owned(),
                ..Default::default()
            }),
            interval_secs: None,
            cron_expr: None,
            enabled: None,
            model_tier: None,
            timezone: None,
            quiet_if_empty: None,
        })
        .await
        .is_err());

    // Budget enforcement: dispatch #1 and #2 succeed; progress updates never reset checks_done;
    // dispatch #3 marks goal expired and disables the loop.
    let due_1 = now + Duration::hours(1) + Duration::seconds(5);
    assert_eq!(
        store
            .dispatch_due(&manager, &messages, &auto_pause, None, due_1)
            .await
            .unwrap(),
        2
    );
    let after_1 = store.get(&goal_a.id).await.unwrap().unwrap();
    assert_eq!(after_1.goal.as_ref().unwrap().checks_done, 1);

    // Updating progress must not reset checks_done.
    let progressed = store
        .update_goal_progress(&goal_a.id, Some("2/3 green"), None, due_1)
        .await
        .unwrap();
    assert_eq!(progressed.checks_done, 1);

    let due_2 = due_1 + Duration::hours(1) + Duration::seconds(5);
    assert_eq!(
        store
            .dispatch_due(&manager, &messages, &auto_pause, None, due_2)
            .await
            .unwrap(),
        2
    );
    let after_2 = store.get(&goal_a.id).await.unwrap().unwrap();
    assert_eq!(after_2.goal.as_ref().unwrap().checks_done, 2);

    // Check #3 exceeds max_checks=2 -> goal_a expires & disables, while goal_b still dispatches.
    let due_3 = due_2 + Duration::hours(1) + Duration::seconds(5);
    assert_eq!(
        store
            .dispatch_due(&manager, &messages, &auto_pause, None, due_3)
            .await
            .unwrap(),
        1
    );
    let expired = store.get(&goal_a.id).await.unwrap().unwrap();
    assert!(!expired.enabled);
    assert!(expired.next_run_at.is_none());
    assert_eq!(
        expired.goal.as_ref().unwrap().goal_status,
        GOAL_STATUS_EXPIRED
    );

    // Expired goal cannot be re-enabled via update or triggered via run_now.
    assert!(store
        .update(
            &goal_a.id,
            UpdateAgentLoopInput {
                enabled: Some(true),
                ..Default::default()
            },
            due_3,
        )
        .await
        .is_err());
    let run_now_err = store
        .run_now(&goal_a.id, &manager, &messages, &auto_pause, None, due_3)
        .await
        .unwrap_err();
    assert!(
        run_now_err.to_string().contains("no longer active"),
        "unexpected error: {run_now_err}"
    );
    // Goal loops cannot disable quiet_if_empty.
    assert!(store
        .update(
            &goal_b.id,
            UpdateAgentLoopInput {
                quiet_if_empty: Some(false),
                ..Default::default()
            },
            due_3,
        )
        .await
        .is_err());

    // Ephemeral goal context prepared for execution.
    let skills = crate::skill_manager::SkillManager::new(std::path::PathBuf::from("/nonexistent"));
    let exec_ctx = prepare_routine_execution(pool.as_ref(), &skills, &goal_b.id)
        .await
        .unwrap();
    assert!(exec_ctx
        .ephemeral_messages
        .iter()
        .any(|m| m.id.starts_with("goal-context:")));
}
