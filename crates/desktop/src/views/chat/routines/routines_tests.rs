use serde_json::json;

use super::model::{
    Cadence, IntervalUnit, RoutineDraft, RoutineLoop, Timezone, detect_cadence, schedule_label,
    status_label,
};

fn routine(value: serde_json::Value) -> RoutineLoop {
    serde_json::from_value(value).expect("routine parses")
}

fn draft() -> RoutineDraft {
    RoutineDraft {
        name: "Morning briefing".to_owned(),
        prompt: "Summarize status.".to_owned(),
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
fn a_preset_draft_creates_a_cron_routine() {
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
fn an_interval_update_clears_cron_and_tier_explicitly() {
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
fn invalid_drafts_are_refused_before_sending() {
    let mut d = draft();
    d.name = "  ".to_owned();
    assert_eq!(d.create_body("main").unwrap_err(), "Name the routine.");
    let mut d = draft();
    d.prompt = String::new();
    assert_eq!(
        d.create_body("main").unwrap_err(),
        "Write the routine's prompt."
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
fn a_draft_round_trips_from_a_saved_routine() {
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
fn an_interval_is_typed_in_the_largest_unit_that_holds_it_whole() {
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
fn raw_run_states_become_words() {
    assert_eq!(status_label("skipped_paused"), "Skipped: bot paused");
    assert_eq!(status_label("skipped_budget"), "Skipped: over budget");
    assert_eq!(status_label("quiet"), "Quiet");
    assert_eq!(status_label("failed"), "Failed");
    assert_eq!(status_label("weird_new_state"), "Weird new state");
}

#[test]
fn bodies_only_use_fields_the_server_requests_accept() {
    use std::collections::BTreeSet;
    // `CreateAgentLoopRequest` / `UpdateAgentLoopRequest` in crates/server/src/routes/agent_loops.rs.
    let create: BTreeSet<&str> = [
        "agentId",
        "name",
        "prompt",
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
fn a_failed_read_keeps_the_list_already_shown() {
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
