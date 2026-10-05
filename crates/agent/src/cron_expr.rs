use chrono::{DateTime, Datelike, Duration, Timelike, Utc};
use chrono_tz::Tz;

use rushdino_common::{AppError, Result};

/// A five-field cron expression: minute, hour, day of month, month, day of week.
/// Each field is `*`, `*/step` or one exact value.
#[derive(Debug)]
pub(crate) struct CronExpr {
    minute: CronField,
    hour: CronField,
    day_of_month: CronField,
    month: CronField,
    day_of_week: CronField,
}

#[derive(Debug)]
enum CronField {
    Any,
    Step(u32),
    Exact(u32),
}

impl CronExpr {
    pub(crate) fn parse(expr: &str) -> Result<Self> {
        let parts = expr.split_whitespace().collect::<Vec<_>>();
        if parts.len() != 5 {
            return Err(AppError::Validation(
                "cron schedule requires 5 fields".to_owned(),
            ));
        }
        Ok(Self {
            minute: CronField::parse(parts[0], 0, 59)?,
            hour: CronField::parse(parts[1], 0, 23)?,
            day_of_month: CronField::parse(parts[2], 1, 31)?,
            month: CronField::parse(parts[3], 1, 12)?,
            day_of_week: CronField::parse(parts[4], 0, 6)?,
        })
    }

    /// The first whole minute after `now` that matches in `tz`, searched up to a year ahead.
    pub(crate) fn next_after(&self, now: DateTime<Utc>, tz: Tz) -> Result<DateTime<Utc>> {
        let mut cursor = now + Duration::minutes(1);
        cursor = cursor
            .with_second(0)
            .and_then(|dt| dt.with_nanosecond(0))
            .ok_or_else(|| AppError::Validation("unable to align cron cursor".to_owned()))?;

        for _ in 0..(366 * 24 * 60) {
            if self.matches(cursor, tz) {
                return Ok(cursor);
            }
            cursor += Duration::minutes(1);
        }

        Err(AppError::Validation(
            "could not compute next cron occurrence".to_owned(),
        ))
    }

    fn matches(&self, dt: DateTime<Utc>, tz: Tz) -> bool {
        let local = dt.with_timezone(&tz);
        self.minute.matches(local.minute())
            && self.hour.matches(local.hour())
            && self.day_of_month.matches(local.day())
            && self.month.matches(local.month())
            && self
                .day_of_week
                .matches(local.weekday().num_days_from_sunday())
    }
}

impl CronField {
    fn parse(raw: &str, min: u32, max: u32) -> Result<Self> {
        if raw == "*" {
            return Ok(Self::Any);
        }
        if let Some(step) = raw.strip_prefix("*/") {
            let value = step
                .parse::<u32>()
                .map_err(|_| AppError::Validation(format!("invalid cron step: {raw}")))?;
            if value == 0 {
                return Err(AppError::Validation(format!("invalid cron step: {raw}")));
            }
            return Ok(Self::Step(value));
        }
        let value = raw
            .parse::<u32>()
            .map_err(|_| AppError::Validation(format!("invalid cron field: {raw}")))?;
        if value < min || value > max {
            return Err(AppError::Validation(format!(
                "cron field out of range: {raw}"
            )));
        }
        Ok(Self::Exact(value))
    }

    fn matches(&self, value: u32) -> bool {
        match self {
            Self::Any => true,
            Self::Step(step) => value.is_multiple_of(*step),
            Self::Exact(exact) => value == *exact,
        }
    }
}

#[cfg(test)]
#[path = "cron_expr_tests.rs"]
mod tests;
