use chrono::{Duration, NaiveDate, NaiveDateTime};
use rushdino_common::config::DreamingConfig;

use super::is_due;

fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 10, day)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
}

fn settings() -> DreamingConfig {
    DreamingConfig {
        window_start_hour: 2,
        window_end_hour: 6,
        idle_minutes: 30,
        ..DreamingConfig::default()
    }
}

const BUSY: Option<Duration> = None;

#[test]
fn a_dream_runs_once_in_the_overnight_window() {
    let settings = settings();
    assert!(is_due(&settings, at(19, 3, 0), Some(at(18, 2, 0)), BUSY));
    assert!(!is_due(&settings, at(19, 3, 0), Some(at(19, 2, 0)), BUSY));
    assert!(
        is_due(&settings, at(19, 2, 0), Some(at(18, 3, 0)), BUSY),
        "the window just opened"
    );
    assert!(
        !is_due(&settings, at(19, 12, 0), Some(at(18, 2, 0)), BUSY),
        "outside the window and busy"
    );
}

#[test]
fn a_missed_window_runs_at_the_next_idle_period() {
    let settings = settings();
    let missed = Some(at(18, 3, 0));
    assert!(!is_due(
        &settings,
        at(19, 9, 0),
        missed,
        Some(Duration::minutes(29))
    ));
    assert!(is_due(
        &settings,
        at(19, 9, 0),
        missed,
        Some(Duration::minutes(30))
    ));
    assert!(
        !is_due(
            &settings,
            at(19, 9, 0),
            Some(at(19, 8, 0)),
            Some(Duration::hours(2))
        ),
        "it already ran after the window opened"
    );
    assert!(
        is_due(&settings, at(19, 9, 0), None, Some(Duration::hours(1))),
        "never dreamed"
    );
}

#[test]
fn before_the_window_opens_the_previous_window_counts() {
    let settings = settings();
    assert!(!is_due(
        &settings,
        at(19, 1, 0),
        Some(at(18, 4, 0)),
        Some(Duration::hours(3))
    ));
    assert!(is_due(
        &settings,
        at(19, 1, 0),
        Some(at(18, 1, 0)),
        Some(Duration::hours(3))
    ));
}

#[test]
fn a_window_may_wrap_past_midnight() {
    let settings = DreamingConfig {
        window_start_hour: 23,
        window_end_hour: 2,
        ..settings()
    };
    assert!(is_due(&settings, at(19, 0, 30), Some(at(18, 12, 0)), BUSY));
    assert!(is_due(&settings, at(19, 23, 30), Some(at(19, 12, 0)), BUSY));
    assert!(!is_due(&settings, at(19, 2, 30), Some(at(18, 12, 0)), BUSY));
}

#[test]
fn unscheduled_dreaming_never_starts_on_its_own() {
    let settings = DreamingConfig {
        scheduled: false,
        ..settings()
    };
    assert!(!is_due(
        &settings,
        at(19, 3, 0),
        None,
        Some(Duration::hours(5))
    ));
}
