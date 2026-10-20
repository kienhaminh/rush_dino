//! When a scheduled dream is due: once per day, in the local overnight window, or at the next
//! idle period after a missed window.
use chrono::{Duration, NaiveDateTime, NaiveTime, Timelike};
use rushdino_common::config::DreamingConfig;

/// Whether a scheduled dream should start at local time `now`. `last_started` is the local
/// start of the scope's last dream; `idle_for` is how long the server has had no active run
/// (`None` while one is active).
pub fn is_due(
    settings: &DreamingConfig,
    now: NaiveDateTime,
    last_started: Option<NaiveDateTime>,
    idle_for: Option<Duration>,
) -> bool {
    if !settings.scheduled {
        return false;
    }
    let window = latest_window_start(settings, now);
    if last_started.is_some_and(|started| started >= window) {
        return false;
    }
    let idle = idle_for.is_some_and(|idle| idle >= Duration::minutes(settings.idle_minutes.into()));
    in_window(settings, now) || idle
}

fn in_window(settings: &DreamingConfig, now: NaiveDateTime) -> bool {
    let (start, end, hour) = (
        settings.window_start_hour,
        settings.window_end_hour,
        now.hour(),
    );
    if start <= end {
        (start..end).contains(&hour)
    } else {
        hour >= start || hour < end
    }
}

/// The start of the most recent window opening at or before `now`.
fn latest_window_start(settings: &DreamingConfig, now: NaiveDateTime) -> NaiveDateTime {
    let opening = NaiveTime::from_hms_opt(settings.window_start_hour, 0, 0).unwrap_or_default();
    let today = now.date().and_time(opening);
    if today <= now {
        today
    } else {
        today - Duration::days(1)
    }
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
