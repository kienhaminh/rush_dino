use serde_json::json;

use super::model::{
    Cadence, IntervalUnit, PlaybookMeta, PlaybookOption, Routine, RoutineDraft, ScheduleKind,
    Timezone, detect_cadence, schedule_label, status_label,
};

fn routine(value: serde_json::Value) -> Routine {
    serde_json::from_value(value).expect("routine parses")
}

fn draft() -> RoutineDraft {
    RoutineDraft {
        name: "Morning briefing".to_owned(),
        prompt: "Summarize status.".to_owned(),
        schedule_kind: ScheduleKind::Recurring,
        skill_name: None,
        playbook_settings: String::new(),
        model_tier: String::new(),
        cadence: Cadence::DailyMorning,
        timezone: Timezone::Local,
        interval: "5".to_owned(),
        interval_unit: IntervalUnit::Minutes,
        cron_expr: String::new(),
        quiet_if_empty: false,
    }
}

#[test]
fn schedule_cadence_labels_interval_split_and_status_formatting() {
    assert_eq!(detect_cadence(None), Cadence::DailyMorning);
    for (cron, cadence) in [
        ("0 * * * *", Cadence::Hourly),
        ("0 7 * * *", Cadence::DailyMorning),
        ("0 9 * * 1-5", Cadence::Weekdays),
        ("0 9 * * 5", Cadence::WeeklyFriday),
        ("*/5 * * * *", Cadence::Cron),
    ] {
        let r = routine(
            json!({ "id": "l", "agentId": "main", "name": "n", "prompt": "p", "cronExpr": cron, "enabled": true }),
        );
        assert_eq!(detect_cadence(Some(&r)), cadence, "{cron}");
    }
    let interval_r = routine(
        json!({ "id": "l", "agentId": "main", "name": "n", "prompt": "p", "intervalSecs": 600, "enabled": true }),
    );
    assert_eq!(detect_cadence(Some(&interval_r)), Cadence::Interval);

    let cron = |c: &str, tz: Option<&str>| {
        routine(
            json!({ "id": "l", "agentId": "main", "name": "n", "prompt": "p", "cronExpr": c, "timezone": tz, "enabled": true }),
        )
    };
    assert_eq!(schedule_label(&cron("0 * * * *", None)), "Hourly");
    assert_eq!(
        schedule_label(&cron("0 7 * * *", Some("local"))),
        "Daily 07:00"
    );
    assert_eq!(
        schedule_label(&cron("*/5 * * * *", Some("UTC"))),
        "Cron: */5 * * * * (UTC)"
    );

    for (secs, expected) in [(7200, "Every 2h"), (300, "Every 5m"), (45, "Every 45s")] {
        let r = routine(
            json!({ "id": "l", "agentId": "main", "name": "n", "prompt": "p", "intervalSecs": secs, "enabled": true }),
        );
        assert_eq!(schedule_label(&r), expected);
    }

    assert_eq!(
        IntervalUnit::split(21_600),
        ("6".to_owned(), IntervalUnit::Hours)
    );
    assert_eq!(
        IntervalUnit::split(5_400),
        ("90".to_owned(), IntervalUnit::Minutes)
    );
    assert_eq!(
        IntervalUnit::split(90),
        ("90".to_owned(), IntervalUnit::Seconds)
    );
    let mut d = draft();
    d.cadence = Cadence::Interval;
    d.interval = "6".to_owned();
    d.interval_unit = IntervalUnit::Hours;
    assert_eq!(
        d.create_body("main").expect("valid")["intervalSecs"],
        json!(21_600)
    );

    for (raw, expected) in [
        ("skipped_paused", "Skipped: bot paused"),
        ("skipped_budget", "Skipped: over budget"),
        ("quiet", "Quiet"),
        ("failed", "Failed"),
        ("weird_new_state", "Weird new state"),
    ] {
        assert_eq!(status_label(raw), expected, "{raw}");
    }
}

#[test]
fn routine_draft_round_trips_and_serializes_allowed_create_and_update_fields() {
    use std::collections::BTreeSet;

    assert_eq!(
        draft().create_body("main").expect("valid"),
        json!({
            "agentId": "main",
            "name": "Morning briefing",
            "prompt": "Summarize status.",
            "cronExpr": "0 7 * * *",
            "timezone": "local",
            "quietIfEmpty": false,
        })
    );

    let mut d = draft();
    d.cadence = Cadence::Interval;
    d.interval = "1,200".to_owned();
    d.interval_unit = IntervalUnit::Seconds;
    d.timezone = Timezone::Utc;
    let body = d.update_body().expect("valid");
    assert_eq!(body["intervalSecs"], json!(1200));
    assert_eq!(body["cronExpr"], json!(null));
    assert_eq!(body["modelTier"], json!(null));
    assert_eq!(body["timezone"], json!("UTC"));

    let saved = routine(json!({
        "id": "l", "agentId": "main", "name": "Check", "prompt": "Look",
        "intervalSecs": 900, "timezone": "UTC", "quietIfEmpty": true,
        "modelTier": "fast", "enabled": false,
    }));
    let round = RoutineDraft::from_routine(&saved);
    assert_eq!(round.cadence, Cadence::Interval);
    assert_eq!(
        (round.interval.as_str(), round.interval_unit),
        ("15", IntervalUnit::Minutes)
    );
    assert_eq!(round.timezone, Timezone::Utc);
    assert!(round.quiet_if_empty);
    assert_eq!(round.model_tier, "fast");

    // `CreateAgentLoopRequest` / `UpdateAgentLoopRequest` in crates/server/src/routes/agent_loops.rs.
    let create: BTreeSet<&str> = [
        "agentId",
        "name",
        "prompt",
        "scheduleKind",
        "runAt",
        "afterSeconds",
        "deliveryMode",
        "skillName",
        "playbookSettings",
        "intervalSecs",
        "cronExpr",
        "enabled",
        "modelTier",
        "timezone",
        "quietIfEmpty",
    ]
    .into();
    let update: BTreeSet<&str> = [
        "name",
        "prompt",
        "runAt",
        "deliveryMode",
        "skillName",
        "playbookSettings",
        "intervalSecs",
        "cronExpr",
        "enabled",
        "modelTier",
        "timezone",
        "quietIfEmpty",
    ]
    .into();
    let mut tiered = draft();
    tiered.model_tier = "fast".into();
    let create_body = tiered.create_body("main").unwrap();
    assert!(
        create_body
            .as_object()
            .unwrap()
            .keys()
            .all(|k| create.contains(k.as_str()))
    );
    let update_body = tiered.update_body().unwrap();
    assert!(
        update_body
            .as_object()
            .unwrap()
            .keys()
            .all(|k| update.contains(k.as_str()))
    );
}

#[test]
fn routine_draft_create_body_rejects_invalid_inputs() {
    let mut d = draft();
    d.name = "  ".to_owned();
    assert_eq!(d.create_body("main").unwrap_err(), "Name the routine.");

    let mut d = draft();
    d.prompt = String::new();
    assert_eq!(
        d.create_body("main").unwrap_err(),
        "Write the routine's prompt or pick a playbook."
    );

    let mut d = draft();
    d.cadence = Cadence::Interval;
    d.interval = "0".to_owned();
    assert_eq!(
        d.create_body("main").unwrap_err(),
        "Routines run at most every 15 minutes."
    );
    d.interval = "14".to_owned();
    d.interval_unit = IntervalUnit::Minutes;
    assert_eq!(
        d.create_body("main").unwrap_err(),
        "Routines run at most every 15 minutes."
    );
    d.interval = "abc".to_owned();
    assert!(d.create_body("main").is_err());
    d.interval = i64::MAX.to_string();
    d.interval_unit = IntervalUnit::Hours;
    assert_eq!(
        d.create_body("main").unwrap_err(),
        "That interval is too long."
    );

    let mut d = draft();
    d.cadence = Cadence::Cron;
    d.cron_expr = "  ".to_owned();
    assert_eq!(
        d.create_body("main").unwrap_err(),
        "Enter a cron expression."
    );
}

#[test]
fn playbook_selection_and_one_shot_checkins_build_valid_bodies() {
    let mut d = draft();
    d.prompt = String::new();
    let option = PlaybookOption {
        name: "morning-brief".to_owned(),
        description: "Morning brief".to_owned(),
        enabled: true,
        playbook: Some(PlaybookMeta {
            default_schedule: Some("0 9 * * 1-5".to_owned()),
            needs: vec!["calendar".to_owned()],
            read_only: true,
            preferences: vec!["send_time".to_owned()],
        }),
    };
    d.select_playbook(Some(&option), true);
    assert_eq!(d.cadence, Cadence::Weekdays);
    assert_eq!(d.cron_expr, "0 9 * * 1-5");
    d.playbook_settings = r#"{"maxBullets": 5}"#.to_owned();
    let body = d.create_body("main").expect("playbook draft valid");
    assert_eq!(body["skillName"], json!("morning-brief"));
    assert_eq!(body["playbookSettings"], json!({ "maxBullets": 5 }));
    assert_eq!(body["prompt"], json!(""));
    d.playbook_settings = "not json".to_owned();
    assert!(d.create_body("main").is_err());

    let mut once = draft();
    once.schedule_kind = ScheduleKind::Once;
    once.interval = "15".to_owned();
    once.interval_unit = IntervalUnit::Minutes;
    once.quiet_if_empty = true;
    let body = once.create_body("main").expect("valid once check-in");
    assert_eq!(body["scheduleKind"], json!("once"));
    assert_eq!(body["afterSeconds"], json!(900));
    assert_eq!(body["deliveryMode"], json!("same_thread"));
    assert_eq!(body["quietIfEmpty"], json!(true));

    let r = routine(json!({
        "id": "c1", "agentId": "main", "name": "Check deploy", "prompt": "Verify p95",
        "scheduleKind": "once", "runAt": "2026-12-21T09:15:00Z", "enabled": true
    }));
    assert!(schedule_label(&r).starts_with("Once, "));
}

#[test]
fn list_after_read_preserves_existing_items_on_refresh_error() {
    use super::model::list_after_read;
    assert_eq!(
        list_after_read(Some(Ok(vec![1])), Err("x".into())),
        Some(Ok(vec![1]))
    );
    assert_eq!(
        list_after_read::<i32>(None, Err("x".into())),
        Some(Err("x".into()))
    );
    assert_eq!(
        list_after_read(Some(Ok(vec![1])), Ok(vec![2])),
        Some(Ok(vec![2]))
    );
}
