//! Pure schedule validation and next-run calculation for `Once`, `Interval`, and 5-field `Cron`.
use chrono::{
    DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc,
};
use rushdino_common::{AppError, Result};

use super::types::{RoutineSchedule, RoutineTimezone};
use crate::constants::{
    ROUTINE_MAX_INTERVAL_SECS, ROUTINE_MAX_ONCE_DELAY_SECS, ROUTINE_MIN_INTERVAL_SECS,
    ROUTINE_MIN_ONCE_DELAY_SECS,
};

impl RoutineSchedule {
    /// Serializes into `(schedule_kind, schedule_value, timezone)` SQLite columns.
    pub(crate) fn to_columns(&self) -> (&'static str, String, RoutineTimezone) {
        match self {
            Self::Once { at } => ("once", at.to_rfc3339(), RoutineTimezone::Utc),
            Self::Interval { secs } => ("interval", secs.to_string(), RoutineTimezone::Utc),
            Self::Cron { expr, timezone } => ("cron", expr.trim().to_owned(), *timezone),
        }
    }

    /// Reconstructs a [`RoutineSchedule`] from persisted SQLite columns.
    pub(crate) fn from_columns(kind: &str, value: &str, timezone: RoutineTimezone) -> Result<Self> {
        match kind.trim() {
            "once" => {
                let at = DateTime::parse_from_rfc3339(value.trim())
                    .map(|dt| dt.with_timezone(&Utc))
                    .map_err(|_| {
                        AppError::Validation(format!("invalid one-shot timestamp '{value}'"))
                    })?;
                Ok(Self::Once { at })
            }
            "interval" => {
                let secs = value.trim().parse::<u64>().map_err(|_| {
                    AppError::Validation(format!("invalid interval seconds '{value}'"))
                })?;
                Ok(Self::Interval { secs })
            }
            "cron" => Ok(Self::Cron {
                expr: value.trim().to_owned(),
                timezone,
            }),
            other => Err(AppError::Validation(format!(
                "unsupported routine schedule kind '{other}'"
            ))),
        }
    }

    /// Parses a [`RoutineSchedule`] from external API / tool input fields.
    pub fn from_parts(
        kind: &str,
        run_at: Option<&str>,
        after_secs: Option<i64>,
        interval_secs: Option<u64>,
        cron_expr: Option<&str>,
        timezone: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Self> {
        match kind.trim().to_ascii_lowercase().as_str() {
            "once" => {
                if let Some(raw) = run_at.map(str::trim).filter(|s| !s.is_empty()) {
                    let at = DateTime::parse_from_rfc3339(raw)
                        .map(|d| d.with_timezone(&Utc))
                        .map_err(|_| {
                            AppError::Validation(format!("invalid RFC3339 timestamp '{raw}'"))
                        })?;
                    Ok(Self::Once { at })
                } else if let Some(secs) = after_secs {
                    Ok(Self::Once {
                        at: now + Duration::seconds(secs),
                    })
                } else {
                    Err(AppError::Validation(
                        "schedule kind 'once' requires 'run_at' or 'after_secs'".into(),
                    ))
                }
            }
            "interval" => {
                let secs = interval_secs.ok_or_else(|| {
                    AppError::Validation(
                        "schedule kind 'interval' requires positive 'interval_secs'".into(),
                    )
                })?;
                Ok(Self::Interval { secs })
            }
            "cron" => {
                let expr = cron_expr
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::Validation("schedule kind 'cron' requires 'cron_expr'".into())
                    })?;
                let tz = timezone.map(RoutineTimezone::parse).unwrap_or_default();
                Ok(Self::Cron {
                    expr: expr.to_owned(),
                    timezone: tz,
                })
            }
            other => Err(AppError::Validation(format!(
                "invalid schedule kind '{other}' (expected 'once', 'interval', or 'cron')"
            ))),
        }
    }

    /// Validates schedule syntax and enforces minimum spacing / maximum horizon bounds.
    pub fn validate(&self, now: DateTime<Utc>) -> Result<()> {
        match self {
            Self::Once { at } => {
                let delta = (*at - now).num_seconds();
                if delta < ROUTINE_MIN_ONCE_DELAY_SECS {
                    return Err(AppError::Validation(
                        "one-shot routines must be scheduled at least 1 minute in the future"
                            .into(),
                    ));
                }
                if delta > ROUTINE_MAX_ONCE_DELAY_SECS {
                    return Err(AppError::Validation(
                        "one-shot routines must be scheduled within 30 days".into(),
                    ));
                }
                Ok(())
            }
            Self::Interval { secs } => {
                if *secs < ROUTINE_MIN_INTERVAL_SECS {
                    return Err(AppError::Validation(
                        "recurring routines must run at most every 15 minutes (900 seconds)".into(),
                    ));
                }
                if *secs > ROUTINE_MAX_INTERVAL_SECS {
                    return Err(AppError::Validation(
                        "recurring interval cannot exceed 30 days".into(),
                    ));
                }
                Ok(())
            }
            Self::Cron { expr, timezone } => {
                let parsed = CronExpr::parse(expr)?;
                let mut cursor = now;
                let mut prev: Option<DateTime<Utc>> = None;
                for _ in 0..4 {
                    let Some(next) = parsed.next_after(cursor, *timezone) else {
                        return Err(AppError::Validation(format!(
                            "cron expression '{expr}' has no upcoming run within a year"
                        )));
                    };
                    if let Some(p) = prev
                        && (next - p).num_seconds() < ROUTINE_MIN_INTERVAL_SECS as i64
                    {
                        return Err(AppError::Validation(
                            "cron routines must be at least 15 minutes apart".into(),
                        ));
                    }
                    prev = Some(next);
                    cursor = next;
                }
                Ok(())
            }
        }
    }

    /// Computes the next UTC run time strictly after `now`, or `None` when a one-shot has passed.
    pub fn next_run_after(&self, now: DateTime<Utc>) -> Result<Option<DateTime<Utc>>> {
        match self {
            Self::Once { at } => Ok((*at > now).then_some(*at)),
            Self::Interval { secs } => Ok(Some(now + Duration::seconds(*secs as i64))),
            Self::Cron { expr, timezone } => {
                let parsed = CronExpr::parse(expr)?;
                Ok(parsed.next_after(now, *timezone))
            }
        }
    }

    pub fn is_once(&self) -> bool {
        matches!(self, Self::Once { .. })
    }
}

/// Minimal 5-field cron expression (`minute hour dom month dow`, 0/7 = Sunday).
struct CronExpr {
    minutes: [bool; 60],
    hours: [bool; 24],
    doms: [bool; 32],
    months: [bool; 13],
    dows: [bool; 7],
    dom_any: bool,
    dow_any: bool,
}

impl CronExpr {
    fn parse(raw: &str) -> Result<Self> {
        let parts: Vec<&str> = raw.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(AppError::Validation(
                "cron expression must have exactly 5 fields: 'min hour dom month dow'".into(),
            ));
        }

        let mut minutes = [false; 60];
        parse_field(parts[0], 0, 59, false, &mut minutes)?;
        let mut hours = [false; 24];
        parse_field(parts[1], 0, 23, false, &mut hours)?;
        let mut doms = [false; 32];
        parse_field(parts[2], 1, 31, false, &mut doms)?;
        let mut months = [false; 13];
        parse_field(parts[3], 1, 12, false, &mut months)?;
        let mut dows = [false; 7];
        parse_field(parts[4], 0, 7, true, &mut dows)?;

        Ok(Self {
            minutes,
            hours,
            doms,
            months,
            dows,
            dom_any: parts[2] == "*",
            dow_any: parts[4] == "*",
        })
    }

    fn matches_day(&self, dom: u32, dow: u32) -> bool {
        let dom_ok = self.doms[dom as usize];
        let dow_ok = self.dows[dow as usize];
        match (self.dom_any, self.dow_any) {
            (true, true) => true,
            (true, false) => dow_ok,
            (false, true) => dom_ok,
            (false, false) => dom_ok || dow_ok,
        }
    }

    fn next_after(&self, now: DateTime<Utc>, tz: RoutineTimezone) -> Option<DateTime<Utc>> {
        match tz {
            RoutineTimezone::Utc => {
                let start = truncate_minute(now.naive_utc()) + Duration::minutes(1);
                let end = start + Duration::days(400);
                self.find_naive(start, end)
                    .map(|ndt| Utc.from_utc_datetime(&ndt))
            }
            RoutineTimezone::Local => {
                let local_now = now.with_timezone(&Local);
                let start = truncate_minute(local_now.naive_local()) + Duration::minutes(1);
                let end = start + Duration::days(400);
                let mut cursor = start;
                while let Some(ndt) = self.find_naive(cursor, end) {
                    if let Some(local_dt) = Local.from_local_datetime(&ndt).earliest() {
                        let utc = local_dt.with_timezone(&Utc);
                        if utc > now {
                            return Some(utc);
                        }
                    }
                    cursor = ndt + Duration::minutes(1);
                }
                None
            }
        }
    }

    fn find_naive(&self, start: NaiveDateTime, end: NaiveDateTime) -> Option<NaiveDateTime> {
        let mut dt = start;
        while dt <= end {
            if !self.months[dt.month() as usize] {
                let (y, m) = if dt.month() == 12 {
                    (dt.year() + 1, 1)
                } else {
                    (dt.year(), dt.month() + 1)
                };
                dt = NaiveDate::from_ymd_opt(y, m, 1)?.and_hms_opt(0, 0, 0)?;
                continue;
            }
            let dow = dt.weekday().num_days_from_sunday();
            if !self.matches_day(dt.day(), dow) {
                dt = (dt.date() + Duration::days(1)).and_hms_opt(0, 0, 0)?;
                continue;
            }
            if !self.hours[dt.hour() as usize] {
                dt = (dt + Duration::hours(1)).with_minute(0)?;
                continue;
            }
            if !self.minutes[dt.minute() as usize] {
                dt += Duration::minutes(1);
                continue;
            }
            return Some(dt);
        }
        None
    }
}

fn truncate_minute(dt: NaiveDateTime) -> NaiveDateTime {
    dt.with_second(0)
        .and_then(|d| d.with_nanosecond(0))
        .unwrap_or(dt)
}

fn parse_field(
    field: &str,
    min: usize,
    max: usize,
    wrap_sunday: bool,
    out: &mut [bool],
) -> Result<()> {
    if field.is_empty() {
        return Err(AppError::Validation("empty cron field".into()));
    }
    for part in field.split(',') {
        let (base, step) = match part.split_once('/') {
            Some((b, s)) => {
                let step = s.parse::<usize>().map_err(|_| {
                    AppError::Validation(format!("invalid cron step '{s}' in '{field}'"))
                })?;
                if step == 0 {
                    return Err(AppError::Validation("cron step must be >= 1".into()));
                }
                (b, step)
            }
            None => (part, 1),
        };

        let (start, end) = if base == "*" {
            (min, if wrap_sunday { 6 } else { max })
        } else if let Some((a, b)) = base.split_once('-') {
            let s = parse_num(a, min, max, field)?;
            let e = parse_num(b, min, max, field)?;
            if s > e {
                return Err(AppError::Validation(format!(
                    "inverted cron range '{base}' in '{field}'"
                )));
            }
            (s, e)
        } else {
            let v = parse_num(base, min, max, field)?;
            let end = if part.contains('/') {
                if wrap_sunday { 6 } else { max }
            } else {
                v
            };
            (v, end)
        };

        let mut v = start;
        while v <= end {
            let idx = if wrap_sunday && v == 7 { 0 } else { v };
            out[idx] = true;
            v += step;
        }
    }
    if !out.iter().any(|&b| b) {
        return Err(AppError::Validation(format!(
            "cron field '{field}' matches no values"
        )));
    }
    Ok(())
}

fn parse_num(raw: &str, min: usize, max: usize, field: &str) -> Result<usize> {
    let val = raw
        .parse::<usize>()
        .map_err(|_| AppError::Validation(format!("invalid cron value '{raw}' in '{field}'")))?;
    if val < min || val > max {
        return Err(AppError::Validation(format!(
            "cron value {val} out of range {min}..={max} in '{field}'"
        )));
    }
    Ok(val)
}
