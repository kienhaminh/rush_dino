use chrono::{DateTime, Datelike, Duration, Local, TimeZone, Timelike, Utc};

use rushdino_common::{AppError, Result};

/// Routines run at most every 15 minutes. Each run is a full bot turn on the user's
/// subscription; a faster loop spends quota on results nobody reads in time.
pub(crate) const MIN_INTERVAL_SECS: i64 = 15 * 60;
const MAX_INTERVAL_SECS: i64 = 365 * 24 * 3600;
/// Routines that can be on at once, across all bots.
pub(crate) const MAX_ENABLED_ROUTINES: i64 = 20;

/// One-shot check-in bounds.
pub(crate) const MIN_ONCE_DELAY_SECS: i64 = 60;
pub(crate) const MAX_ONCE_DELAY_SECS: i64 = 30 * 24 * 3600;
pub(crate) const MAX_ACTIVE_ONE_SHOTS: i64 = 10;
pub(crate) const MAX_ACTIVE_ONE_SHOTS_PER_CHAT: i64 = 3;
pub(crate) const MAX_REARMS_LIMIT: i64 = 3;
pub(crate) const MAX_PLAYBOOK_SETTINGS_BYTES: usize = 8 * 1024;

/// Stricter bounds for Watch-mode one-shot check-ins created inside outside channels.
pub(crate) const CHANNEL_ONCE_MIN_DELAY_SECS: i64 = 5 * 60;
pub(crate) const CHANNEL_ONCE_MAX_DELAY_SECS: i64 = 24 * 3600;
pub(crate) const CHANNEL_MAX_ACTIVE_ONE_SHOTS: i64 = 1;
pub(crate) const CHANNEL_MAX_REARMS: i64 = 1;

pub(super) fn format_utc(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[derive(Debug, Clone)]
pub(super) enum LoopSchedule {
    Interval(i64),
    Cron(CronSchedule),
}

impl LoopSchedule {
    pub(super) fn next_after_in_tz(
        &self,
        after: DateTime<Utc>,
        timezone: Option<&str>,
    ) -> DateTime<Utc> {
        match self {
            // A routine saved before the 15-minute floor keeps running, at the floor.
            Self::Interval(secs) => after + Duration::seconds((*secs).max(MIN_INTERVAL_SECS)),
            Self::Cron(cron) => {
                let from = if cron.min_gap_secs() < MIN_INTERVAL_SECS {
                    after + Duration::seconds(MIN_INTERVAL_SECS) - Duration::minutes(1)
                } else {
                    after
                };
                if timezone.is_some_and(|tz| tz.eq_ignore_ascii_case("local")) {
                    cron.next_after_local(from)
                } else {
                    cron.next_after(from)
                }
            }
        }
    }
}

pub(super) fn normalize_timezone(raw: Option<&str>) -> Result<Option<String>> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.eq_ignore_ascii_case("local") {
        Ok(Some("local".to_owned()))
    } else if trimmed.eq_ignore_ascii_case("utc") {
        Ok(Some("UTC".to_owned()))
    } else {
        Err(AppError::Validation(
            "timezone must be either \"UTC\" or \"local\"".to_owned(),
        ))
    }
}

/// A schedule being saved: it must not run more often than every 15 minutes.
pub(super) fn validate_schedule(
    interval_secs: Option<i64>,
    cron_expr: Option<&str>,
) -> Result<LoopSchedule> {
    let schedule = stored_schedule(interval_secs, cron_expr)?;
    match &schedule {
        LoopSchedule::Interval(secs) if *secs < MIN_INTERVAL_SECS => {
            Err(AppError::Validation(format!(
                "intervalSecs must be between {MIN_INTERVAL_SECS} (15 minutes) and {MAX_INTERVAL_SECS}"
            )))
        }
        LoopSchedule::Cron(cron) if cron.min_gap_secs() < MIN_INTERVAL_SECS => {
            Err(AppError::Validation(format!(
                "cronExpr can run {} min apart; routines run at most every 15 minutes",
                cron.min_gap_secs() / 60
            )))
        }
        _ => Ok(schedule),
    }
}

/// A schedule as saved. One saved before the 15-minute floor still parses, and
/// [`LoopSchedule::next_after_in_tz`] runs it at the floor.
pub(super) fn stored_schedule(
    interval_secs: Option<i64>,
    cron_expr: Option<&str>,
) -> Result<LoopSchedule> {
    let cron_trimmed = cron_expr.map(str::trim).filter(|s| !s.is_empty());
    match (interval_secs, cron_trimmed) {
        (Some(_), Some(_)) => Err(AppError::Validation(
            "specify either intervalSecs or cronExpr, not both".to_owned(),
        )),
        (None, None) => Err(AppError::Validation(
            "either intervalSecs or cronExpr is required".to_owned(),
        )),
        (Some(secs), None) => {
            if !(1..=MAX_INTERVAL_SECS).contains(&secs) {
                return Err(AppError::Validation(format!(
                    "intervalSecs must be between {MIN_INTERVAL_SECS} (15 minutes) and {MAX_INTERVAL_SECS}"
                )));
            }
            Ok(LoopSchedule::Interval(secs))
        }
        (None, Some(expr)) => Ok(LoopSchedule::Cron(CronSchedule::parse(expr)?)),
    }
}

#[derive(Debug, Clone)]
struct CronField {
    wildcard: bool,
    allowed: Vec<bool>,
}

impl CronField {
    fn parse(raw: &str, min: u32, max: u32, map_seven_to_zero: bool) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation("empty cron field".to_owned()));
        }
        let wildcard = trimmed == "*";
        let mut allowed = vec![false; (max + 1) as usize];

        for part in trimmed.split(',') {
            let part = part.trim();
            if part.is_empty() {
                return Err(AppError::Validation(format!(
                    "invalid cron part in {raw:?}"
                )));
            }
            let (range_part, step) = match part.split_once('/') {
                Some((left, step_raw)) => {
                    let step: u32 = step_raw.parse().map_err(|_| {
                        AppError::Validation(format!("invalid cron step {step_raw:?}"))
                    })?;
                    if step == 0 {
                        return Err(AppError::Validation(
                            "cron step must be positive".to_owned(),
                        ));
                    }
                    (left, step)
                }
                None => (part, 1),
            };

            let (start, end) = if range_part == "*" {
                (min, max)
            } else if let Some((a, b)) = range_part.split_once('-') {
                let start: u32 = a
                    .parse()
                    .map_err(|_| AppError::Validation(format!("invalid cron value {a:?}")))?;
                let end: u32 = b
                    .parse()
                    .map_err(|_| AppError::Validation(format!("invalid cron value {b:?}")))?;
                if start < min || end > max || start > end {
                    return Err(AppError::Validation(format!(
                        "cron range {start}-{end} out of bounds {min}..={max}"
                    )));
                }
                (start, end)
            } else {
                let single: u32 = range_part.parse().map_err(|_| {
                    AppError::Validation(format!("invalid cron value {range_part:?}"))
                })?;
                if single < min || single > max {
                    return Err(AppError::Validation(format!(
                        "cron value {single} out of bounds {min}..={max}"
                    )));
                }
                (single, if step > 1 { max } else { single })
            };

            let mut v = start;
            while v <= end {
                let normalized = if map_seven_to_zero && v == 7 { 0 } else { v };
                allowed[normalized as usize] = true;
                v = v.saturating_add(step);
            }
        }

        Ok(Self { wildcard, allowed })
    }

    fn matches(&self, value: u32) -> bool {
        self.allowed.get(value as usize).copied().unwrap_or(false)
    }
}

#[derive(Debug, Clone)]
pub struct CronSchedule {
    minute: CronField,
    hour: CronField,
    dom: CronField,
    month: CronField,
    dow: CronField,
}

/// Returns `true` when an agent routine or check-in response signals nothing actionable occurred.
pub fn is_quiet_reply(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return true;
    }
    let normalized = trimmed.trim_matches('`').trim();
    normalized.eq_ignore_ascii_case("[NO_UPDATE]")
        || normalized.eq_ignore_ascii_case("NO_UPDATE")
        || normalized.eq_ignore_ascii_case("[NO_REPLY]")
        || normalized.eq_ignore_ascii_case("NO_REPLY")
        || normalized.eq_ignore_ascii_case("[quiet]")
}

pub(super) fn validate_once_run_at(
    run_at: Option<&str>,
    after_seconds: Option<i64>,
    now: DateTime<Utc>,
    min_delay: i64,
    max_delay: i64,
) -> Result<DateTime<Utc>> {
    let run_at_trimmed = run_at.map(str::trim).filter(|s| !s.is_empty());
    let due = match (run_at_trimmed, after_seconds) {
        (Some(_), Some(_)) => {
            return Err(AppError::Validation(
                "specify either runAt or afterSeconds for a one-shot check-in, not both".to_owned(),
            ));
        }
        (None, None) => {
            return Err(AppError::Validation(
                "either runAt or afterSeconds is required for a one-shot check-in".to_owned(),
            ));
        }
        (Some(raw), None) => DateTime::parse_from_rfc3339(raw)
            .map_err(|_| {
                AppError::Validation("runAt must be an RFC 3339 timestamp with timezone".to_owned())
            })?
            .with_timezone(&Utc),
        (None, Some(delay)) => {
            if !(min_delay..=max_delay).contains(&delay) {
                return Err(AppError::Validation(format!(
                    "afterSeconds must be between {min_delay} and {max_delay}"
                )));
            }
            now + Duration::seconds(delay)
        }
    };
    let delta = (due - now).num_seconds();
    if delta < min_delay {
        return Err(AppError::Validation(format!(
            "one-shot check-in must be at least {min_delay} seconds in the future"
        )));
    }
    if delta > max_delay {
        return Err(AppError::Validation(format!(
            "one-shot check-in must be at most {max_delay} seconds in the future"
        )));
    }
    Ok(due)
}

pub(super) fn validate_playbook_settings(
    value: Option<&serde_json::Value>,
) -> Result<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    if !value.is_object() {
        return Err(AppError::Validation(
            "playbookSettings must be a JSON object".to_owned(),
        ));
    }
    let encoded = serde_json::to_string(value)
        .map_err(|e| AppError::Validation(format!("invalid playbookSettings: {e}")))?;
    if encoded.len() > MAX_PLAYBOOK_SETTINGS_BYTES {
        return Err(AppError::Validation(format!(
            "playbookSettings exceeds {MAX_PLAYBOOK_SETTINGS_BYTES} bytes"
        )));
    }
    Ok(Some(encoded))
}

impl CronSchedule {
    pub fn parse(expr: &str) -> Result<Self> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(AppError::Validation(
                "cronExpr must be a 5-field UTC expression (minute hour day-of-month month day-of-week)"
                    .to_owned(),
            ));
        }
        Ok(Self {
            minute: CronField::parse(fields[0], 0, 59, false)?,
            hour: CronField::parse(fields[1], 0, 23, false)?,
            dom: CronField::parse(fields[2], 1, 31, false)?,
            month: CronField::parse(fields[3], 1, 12, false)?,
            dow: CronField::parse(fields[4], 0, 7, true)?,
        })
    }

    /// The shortest time between two runs. Minutes and hours set it; days only spread runs
    /// further apart, so an hour that is followed by an allowed hour counts as followed.
    pub fn min_gap_secs(&self) -> i64 {
        let minutes: Vec<u32> = (0..60).filter(|m| self.minute.matches(*m)).collect();
        let (Some(first), Some(last)) = (minutes.first(), minutes.last()) else {
            return i64::MAX;
        };
        let mut gap = minutes
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .min()
            .unwrap_or(u32::MAX);
        let next_hour_runs =
            (0..24).any(|h| self.hour.matches(h) && self.hour.matches((h + 1) % 24));
        if next_hour_runs {
            gap = gap.min(60 - last + first);
        }
        if gap == u32::MAX {
            i64::MAX
        } else {
            i64::from(gap) * 60
        }
    }

    pub fn next_after(&self, after: DateTime<Utc>) -> DateTime<Utc> {
        self.next_after_naive(after.naive_utc()).and_utc()
    }

    pub fn next_after_local(&self, after: DateTime<Utc>) -> DateTime<Utc> {
        let mut cursor = after.with_timezone(&Local).naive_local();
        for _ in 0..8 {
            let next_naive = self.next_after_naive(cursor);
            let mapped = Local.from_local_datetime(&next_naive);
            for candidate in [mapped.earliest(), mapped.latest()].into_iter().flatten() {
                let utc = candidate.with_timezone(&Utc);
                if utc > after {
                    return utc;
                }
            }
            if mapped.earliest().is_none() {
                // Spring-forward gap: the scheduled wall time does not exist on this day.
                if let Some(shifted) = Local
                    .from_local_datetime(&(next_naive + Duration::hours(1)))
                    .earliest()
                {
                    let utc = shifted.with_timezone(&Utc);
                    if utc > after {
                        return utc;
                    }
                }
            }
            cursor = next_naive;
        }
        self.next_after(after)
    }

    fn next_after_naive(&self, after: chrono::NaiveDateTime) -> chrono::NaiveDateTime {
        let truncated = after
            .with_second(0)
            .and_then(|dt| dt.with_nanosecond(0))
            .unwrap_or(after);
        let mut candidate = truncated + Duration::minutes(1);
        let limit = truncated + Duration::days(366 * 4);
        while candidate <= limit {
            if !self.month.matches(candidate.month()) {
                candidate = (candidate + Duration::days(1))
                    .date()
                    .and_hms_opt(0, 0, 0)
                    .unwrap_or(candidate + Duration::days(1));
                continue;
            }
            let dom_ok = self.dom.matches(candidate.day());
            let dow_ok = self.dow.matches(candidate.weekday().num_days_from_sunday());
            let day_matches = if !self.dom.wildcard && !self.dow.wildcard {
                dom_ok || dow_ok
            } else {
                dom_ok && dow_ok
            };
            if !day_matches {
                candidate = (candidate + Duration::days(1))
                    .date()
                    .and_hms_opt(0, 0, 0)
                    .unwrap_or(candidate + Duration::days(1));
                continue;
            }
            if !self.hour.matches(candidate.hour()) {
                candidate = (candidate + Duration::hours(1))
                    .with_minute(0)
                    .unwrap_or(candidate + Duration::hours(1));
                continue;
            }
            if !self.minute.matches(candidate.minute()) {
                candidate += Duration::minutes(1);
                continue;
            }
            return candidate;
        }
        after + Duration::minutes(1)
    }
}
