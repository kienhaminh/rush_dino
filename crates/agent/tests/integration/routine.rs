use chrono::{Duration, TimeZone, Utc};
use rushdino_agent::{
    react_loop::ToolExecutor,
    routine::{NewRoutine, RoutineSchedule, RoutineStore, RoutineTimezone, RoutineUpdate},
    session::SessionStore,
    tools::{BasicToolsConfig, basic_registry},
};
use rushdino_common::models::ToolCall;
use serde_json::json;

#[test]
fn schedule_validates_and_computes_next_runs_for_once_interval_and_cron() {
    let now = Utc.with_ymd_and_hms(2026, 6, 15, 7, 40, 0).unwrap(); // Monday

    // Interval bounds: >= 15 minutes (900s) and <= 30 days.
    assert!(
        RoutineSchedule::Interval { secs: 60 }
            .validate(now)
            .is_err()
    );
    let interval = RoutineSchedule::Interval { secs: 900 };
    interval.validate(now).unwrap();
    assert_eq!(
        interval.next_run_after(now).unwrap(),
        Some(now + Duration::seconds(900))
    );

    // One-shot bounds: 1 minute..=30 days from now.
    assert!(
        RoutineSchedule::Once {
            at: now + Duration::seconds(30)
        }
        .validate(now)
        .is_err()
    );
    let target = now + Duration::minutes(10);
    let once = RoutineSchedule::Once { at: target };
    once.validate(now).unwrap();
    assert_eq!(once.next_run_after(now).unwrap(), Some(target));
    assert_eq!(once.next_run_after(target).unwrap(), None);

    // Cron: rejects sub-15m schedules and malformed syntax.
    assert!(
        RoutineSchedule::Cron {
            expr: "* * * * *".into(),
            timezone: RoutineTimezone::Utc,
        }
        .validate(now)
        .is_err()
    );
    assert!(
        RoutineSchedule::Cron {
            expr: "*/5 * * * *".into(),
            timezone: RoutineTimezone::Utc,
        }
        .validate(now)
        .is_err()
    );
    assert!(
        RoutineSchedule::Cron {
            expr: "bad cron".into(),
            timezone: RoutineTimezone::Utc,
        }
        .validate(now)
        .is_err()
    );

    // Valid daily 08:00 UTC cron advances to 08:00 same day from 07:40.
    let daily = RoutineSchedule::Cron {
        expr: "0 8 * * *".into(),
        timezone: RoutineTimezone::Utc,
    };
    daily.validate(now).unwrap();
    assert_eq!(
        daily.next_run_after(now).unwrap(),
        Some(Utc.with_ymd_and_hms(2026, 6, 15, 8, 0, 0).unwrap())
    );

    // Valid */15 cron advances from 07:40 to 07:45.
    let quarter = RoutineSchedule::Cron {
        expr: "*/15 * * * *".into(),
        timezone: RoutineTimezone::Utc,
    };
    quarter.validate(now).unwrap();
    assert_eq!(
        quarter.next_run_after(now).unwrap(),
        Some(Utc.with_ymd_and_hms(2026, 6, 15, 7, 45, 0).unwrap())
    );

    // Weekday-only cron (Mon-Fri = 1-5): Friday 10:00 -> Monday 09:00.
    let fri = Utc.with_ymd_and_hms(2026, 6, 19, 10, 0, 0).unwrap();
    let weekdays = RoutineSchedule::Cron {
        expr: "0 9 * * 1-5".into(),
        timezone: RoutineTimezone::Utc,
    };
    weekdays.validate(fri).unwrap();
    assert_eq!(
        weekdays.next_run_after(fri).unwrap(),
        Some(Utc.with_ymd_and_hms(2026, 6, 22, 9, 0, 0).unwrap())
    );
}

#[tokio::test]
async fn routine_store_crud_due_selection_and_run_history() {
    let sessions = SessionStore::connect("sqlite::memory:").await.unwrap();
    let store = RoutineStore::from_pool(sessions.pool().clone())
        .await
        .unwrap();
    let now = Utc::now();

    let recurring = store
        .create(
            NewRoutine {
                bot_id: "main".into(),
                name: "PR Check".into(),
                prompt: "Check open pull requests.".into(),
                schedule: RoutineSchedule::Interval { secs: 900 },
                quiet_if_empty: true,
                enabled: true,
            },
            now,
        )
        .await
        .unwrap();
    let once = store
        .create(
            NewRoutine {
                bot_id: "coder".into(),
                name: "Build reminder".into(),
                prompt: "Check if CI finished.".into(),
                schedule: RoutineSchedule::Once {
                    at: now + Duration::minutes(5),
                },
                quiet_if_empty: false,
                enabled: true,
            },
            now,
        )
        .await
        .unwrap();

    // Filter by bot_id.
    assert_eq!(store.list(None).await.unwrap().len(), 2);
    assert_eq!(store.list(Some("coder")).await.unwrap().len(), 1);

    // Neither is due at `now`; `once` is due at `now + 6m`; both due at `now + 20m`.
    assert!(store.due_routines(now).await.unwrap().is_empty());
    let due_6m = store
        .due_routines(now + Duration::minutes(6))
        .await
        .unwrap();
    assert_eq!(due_6m.len(), 1);
    assert_eq!(due_6m[0].id, once.id);

    // Record a run on `once` -> auto-disables because schedule is Once.
    let run = store
        .start_run(&once.id, &once.bot_id, "routine:sess-1")
        .await
        .unwrap();
    store
        .finish_run(
            &run.id,
            &once.id,
            Some("trace-1"),
            "ok",
            Some("CI passed on main."),
            None,
            now + Duration::minutes(6),
        )
        .await
        .unwrap();

    let updated_once = store.get(&once.id).await.unwrap().unwrap();
    assert!(!updated_once.enabled);
    assert_eq!(updated_once.last_status.as_deref(), Some("ok"));
    assert_eq!(
        store.latest_summary(&once.id).await.unwrap().as_deref(),
        Some("CI passed on main.")
    );
    let runs = store.list_runs(&once.id, 10).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].trace_id.as_deref(), Some("trace-1"));

    // Update recurring routine to disabled and delete it.
    let disabled = store
        .update(
            &recurring.id,
            RoutineUpdate {
                enabled: Some(false),
                ..RoutineUpdate::default()
            },
            now,
        )
        .await
        .unwrap();
    assert!(!disabled.enabled);
    assert!(
        store
            .due_routines(now + Duration::hours(1))
            .await
            .unwrap()
            .is_empty()
    );

    assert!(store.delete(&recurring.id).await.unwrap());
    assert!(store.get(&recurring.id).await.unwrap().is_none());
}

#[tokio::test]
async fn routine_tool_creates_lists_updates_and_deletes_routines_with_recoverable_errors() {
    let sessions = SessionStore::connect("sqlite::memory:").await.unwrap();
    let store = RoutineStore::from_pool(sessions.pool().clone())
        .await
        .unwrap();
    let tools =
        basic_registry(BasicToolsConfig::new(std::env::temp_dir()).with_routine(store, "main"));

    // Invalid interval (< 900s) returns recoverable tool error.
    let bad = tools
        .execute(&ToolCall {
            id: "c1".into(),
            name: "routine".into(),
            arguments: json!({
                "action": "create",
                "name": "Too fast",
                "prompt": "Ping",
                "schedule_kind": "interval",
                "interval_secs": 30
            }),
        })
        .await;
    assert!(bad.is_error);

    // Valid create, list, update, delete.
    let created = tools
        .execute(&ToolCall {
            id: "c2".into(),
            name: "routine".into(),
            arguments: json!({
                "action": "create",
                "name": "Morning Digest",
                "prompt": "Summarize today's notes.",
                "schedule_kind": "cron",
                "cron_expr": "0 8 * * *",
                "timezone": "local",
                "quiet_if_empty": true
            }),
        })
        .await;
    assert!(!created.is_error, "unexpected error: {}", created.content);
    let parsed: serde_json::Value = serde_json::from_str(&created.content).unwrap();
    let id = parsed["id"].as_str().unwrap().to_owned();
    assert_eq!(parsed["botId"], "main");

    let listed = tools
        .execute(&ToolCall {
            id: "c3".into(),
            name: "routine".into(),
            arguments: json!({ "action": "list" }),
        })
        .await;
    assert!(!listed.is_error);
    assert!(listed.content.contains("Morning Digest"));

    let updated = tools
        .execute(&ToolCall {
            id: "c4".into(),
            name: "routine".into(),
            arguments: json!({
                "action": "update",
                "id": id,
                "enabled": false
            }),
        })
        .await;
    assert!(!updated.is_error);
    assert!(updated.content.contains("\"enabled\":false"));

    let deleted = tools
        .execute(&ToolCall {
            id: "c5".into(),
            name: "routine".into(),
            arguments: json!({ "action": "delete", "id": id }),
        })
        .await;
    assert!(!deleted.is_error);
}
