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
fn cadence_is_detected_from_the_saved_schedule() {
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
    let r = routine(
        json!({ "id": "l", "agentId": "main", "name": "n", "prompt": "p", "intervalSecs": 600, "enabled": true }),
    );
    assert_eq!(detect_cadence(Some(&r)), Cadence::Interval);
}

#[test]
fn schedule_labels_name_utc_but_not_local_time() {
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
    let every = |s: i64| {
        routine(
            json!({ "id": "l", "agentId": "main", "name": "n", "prompt": "p", "intervalSecs": s, "enabled": true }),
        )
    };
    assert_eq!(schedule_label(&every(7200)), "Every 2h");
    assert_eq!(schedule_label(&every(300)), "Every 5m");
    assert_eq!(schedule_label(&every(45)), "Every 45s");
}

#[test]
fn routine_draft_create_body_serializes_preset_cron_schedule() {
    let body = draft().create_body("main").expect("valid");
    assert_eq!(
        body,
        json!({
            "agentId": "main",
            "name": "Morning briefing",
            "prompt": "Summarize status.",
            "cronExpr": "0 7 * * *",
            "timezone": "local",
            "quietIfEmpty": false,
        })
    );
}

#[test]
fn routine_draft_update_body_clears_cron_and_tier_for_interval() {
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
fn routine_draft_round_trips_from_saved_routine() {
    let r = routine(json!({
        "id": "l", "agentId": "main", "name": "Check", "prompt": "Look",
        "intervalSecs": 900, "timezone": "UTC", "quietIfEmpty": true,
        "modelTier": "fast", "enabled": false,
    }));
    let d = RoutineDraft::from_routine(&r);
    assert_eq!(d.cadence, Cadence::Interval);
    assert_eq!(
        (d.interval.as_str(), d.interval_unit),
        ("15", IntervalUnit::Minutes)
    );
    assert_eq!(d.timezone, Timezone::Utc);
    assert!(d.quiet_if_empty);
    assert_eq!(d.model_tier, "fast");
}

#[test]
fn interval_unit_split_picks_largest_whole_unit_and_round_trips() {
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
}

#[test]
fn status_label_formats_known_and_unknown_run_states() {
    assert_eq!(status_label("skipped_paused"), "Skipped: bot paused");
    assert_eq!(status_label("skipped_budget"), "Skipped: over budget");
    assert_eq!(status_label("quiet"), "Quiet");
    assert_eq!(status_label("failed"), "Failed");
    assert_eq!(status_label("weird_new_state"), "Weird new state");
}

#[test]
fn routine_request_bodies_emit_only_server_accepted_fields() {
    use std::collections::BTreeSet;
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
    let mut d = draft();
    d.model_tier = "fast".into();
    let body = d.create_body("main").unwrap();
    assert!(
        body.as_object()
            .unwrap()
            .keys()
            .all(|k| create.contains(k.as_str())),
        "{body}"
    );
    let body = d.update_body().unwrap();
    assert!(
        body.as_object()
            .unwrap()
            .keys()
            .all(|k| update.contains(k.as_str())),
        "{body}"
    );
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

#[test]
fn playbook_selection_autofills_schedule_and_allows_empty_prompt() {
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
}

#[test]
fn one_shot_checkin_builds_body_and_label() {
    let mut d = draft();
    d.schedule_kind = ScheduleKind::Once;
    d.interval = "15".to_owned();
    d.interval_unit = IntervalUnit::Minutes;
    d.quiet_if_empty = true;
    let body = d.create_body("main").expect("valid once check-in");
    assert_eq!(body["scheduleKind"], json!("once"));
    assert_eq!(body["afterSeconds"], json!(900));
    assert_eq!(body["deliveryMode"], json!("same_thread"));
    assert_eq!(body["quietIfEmpty"], json!(true));

    let r = routine(json!({
        "id": "c1",
        "agentId": "main",
        "name": "Check deploy",
        "prompt": "Verify p95",
        "scheduleKind": "once",
        "runAt": "2026-12-21T09:15:00Z",
        "enabled": true
    }));
    assert!(schedule_label(&r).starts_with("Once, "));
}
