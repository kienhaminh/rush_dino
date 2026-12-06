use chrono::{DateTime, Datelike, Duration, Local, TimeZone, Timelike, Utc};

use rushdino_common::{AppError, Result};

const MIN_INTERVAL_SECS: i64 = 1;
const MAX_INTERVAL_SECS: i64 = 365 * 24 * 3600;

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
            Self::Interval(secs) => after + Duration::seconds(*secs),
            Self::Cron(cron) => {
                if timezone.is_some_and(|tz| tz.eq_ignore_ascii_case("local")) {
                    cron.next_after_local(after)
                } else {
                    cron.next_after(after)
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

pub(super) fn validate_schedule(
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
            if !(MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&secs) {
                return Err(AppError::Validation(format!(
                    "intervalSecs must be between {MIN_INTERVAL_SECS} and {MAX_INTERVAL_SECS}"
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

/// Returns `true` when an agent routine response signals nothing actionable occurred.
pub fn is_quiet_reply(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return true;
    }
    let normalized = trimmed.trim_matches('`').trim();
    normalized.eq_ignore_ascii_case("[NO_UPDATE]")
        || normalized.eq_ignore_ascii_case("NO_UPDATE")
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
