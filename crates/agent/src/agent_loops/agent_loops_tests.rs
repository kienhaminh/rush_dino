use std::str::FromStr;

use chrono::{TimeZone, Utc};
use sqlx::sqlite::SqliteConnectOptions;

use super::*;
use crate::team_ops::{create_agent, PersistTeammateInput};

async fn test_pool() -> Arc<SqlitePool> {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(true);
    let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    pool
}

fn seed_agent(dir: &std::path::Path, name: &str, inbox_enabled: bool) -> AgentManager {
    let manager = AgentManager::new(dir.to_owned());
    create_agent(
        &manager,
        PersistTeammateInput {
            name: name.to_owned(),
            description: Some(format!("{name} specialist")),
            system_prompt: format!("You are {name}."),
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
                interval_secs: Some(60),
                cron_expr: None,
                enabled: Some(true),
                model_tier: None,
                timezone: None,
                quiet_if_empty: None,
            },
            t0,
        )
        .await
        .unwrap();
    assert_eq!(created.next_run_at.as_deref(), Some("2026-11-25T12:01:00Z"));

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
    let t1 = t0 + Duration::seconds(60);
    let count = store
        .dispatch_due(&manager, &message_store, &auto_pause, None, t1)
        .await
        .unwrap();
    assert_eq!(count, 1);

    let inbox = message_store.inbox("scout", false).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert!(inbox[0].content.contains("Check latest updates"));
    assert_eq!(inbox[0].state, AgentMessageState::Pending);

    let after = store.get(&created.id).await.unwrap().unwrap();
    assert_eq!(after.last_status.as_deref(), Some("dispatched"));
    assert_eq!(after.last_message_id.as_deref(), Some(inbox[0].id.as_str()));
    assert_eq!(after.next_run_at.as_deref(), Some("2026-11-25T12:02:00Z"));

    // Pause scout: due tick skips without enqueueing, and manual run_now returns Halted.
    auto_pause
        .record_failure(ItemKind::Agent, "scout", "run-err")
        .await
        .unwrap();
    let t2 = t1 + Duration::seconds(60);
    let count_paused = store
        .dispatch_due(&manager, &message_store, &auto_pause, None, t2)
        .await
        .unwrap();
    assert_eq!(count_paused, 0);
    assert_eq!(message_store.inbox("scout", false).await.unwrap().len(), 1);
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
    let manager = AgentManager::new(dir.path().to_owned());
    let message_store = AgentMessageStore::new(pool.clone());
    let auto_pause = AutoPause::new(pool.as_ref().clone(), 1);
    let store = AgentLoopStore::new(pool.clone());

    for i in 0..8 {
        let _ = auto_pause
            .record_failure(ItemKind::Agent, "main", &format!("r-{i}"))
            .await
            .unwrap();
    }
    assert!(auto_pause.is_paused(ItemKind::Agent, "main").await.unwrap());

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
                interval_secs: Some(60),
                cron_expr: None,
                enabled: Some(true),
                model_tier: Some("fast".to_owned()),
                timezone: None,
                quiet_if_empty: Some(true),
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
    assert_eq!(msg.to_agent, "main");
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
