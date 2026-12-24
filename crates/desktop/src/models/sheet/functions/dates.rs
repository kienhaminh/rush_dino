//! Weeks, working days and parts of a year.

use std::collections::HashSet;

use super::*;

pub(super) const DATES: &[(&str, One)] = &[
    ("DATEVALUE", |w, a| {
        let text = text(w, a, 0)?;
        match number::read(text.trim(), number::Habits::default()) {
            Some(n) if n.look.is_date() => Ok(Value::like(n.value.floor(), n.look)),
            _ => Err(Fault::Value),
        }
    }),
    ("DAYS360", |w, a| {
        let european = optional(w, a, 2, 0.0)? != 0.0;
        let how = if european { Months::Europe } else { Months::Us };
        Ok(Value::number(days_of_30(day(w, a, 0)?, day(w, a, 1)?, how)))
    }),
    ("ISOWEEKNUM", |w, a| {
        Ok(Value::number(day(w, a, 0)?.iso_week().week().into()))
    }),
    ("NETWORKDAYS", |w, a| {
        let (from, to) = (whole_day(w, a, 0)?, whole_day(w, a, 1)?);
        let (first, last) = (from.min(to), from.max(to));
        let free = free_days(w, a)?;
        let free = free.iter().filter(|day| (first..=last).contains(day));
        let days = weekdays_until(last) - weekdays_until(first - 1) - free.count() as i64;
        let days = days as f64;
        Ok(Value::number(if from > to { -days } else { days }))
    }),
    ("WEEKNUM", |w, a| {
        let day = day(w, a, 0)?;
        // The first day of a week, counted from Monday.
        let first = match optional(w, a, 1, 1.0)? as i64 {
            1 | 17 => 6,
            2 => 0,
            kind @ 11..=16 => kind as u32 - 11,
            21 => return Ok(Value::number(day.iso_week().week().into())),
            _ => return Err(Fault::Number),
        };
        let new_year = day.with_ordinal(1).ok_or(Fault::Number)?;
        let before = (new_year.weekday().num_days_from_monday() + 7 - first) % 7;
        Ok(Value::number(((day.ordinal0() + before) / 7 + 1).into()))
    }),
    ("WORKDAY", |w, a| {
        let from = whole_day(w, a, 0)?;
        let days = number(w, a, 1)?.value.trunc() as i64;
        let way = days.signum();
        let after = |days: i64| match way {
            1 => weekday(weekdays_until(from).saturating_add(days)),
            -1 => weekday(weekdays_until(from - 1).saturating_add(days + 1)),
            _ => from,
        };
        let mut free: Vec<_> = free_days(w, a)?.into_iter().collect();
        free.sort_unstable_by_key(|day| day * way);
        // Each free day on the way makes it a day longer.
        let mut passed = 0;
        for day in free {
            if day * way > from * way && day * way <= after(days + passed) * way {
                passed += way;
            }
        }
        let day = after(days + passed) as f64;
        date_of(day).ok_or(Fault::Number)?;
        Ok(like_date(day, &number(w, a, 0)?.look))
    }),
    ("YEARFRAC", |w, a| {
        let (one, other) = (day(w, a, 0)?, day(w, a, 1)?);
        let (from, to) = (one.min(other), one.max(other));
        let days = day_number(to) - day_number(from);
        let basis = optional(w, a, 2, 0.0)?;
        Ok(Value::number(match basis.trunc() as i64 {
            0 => days_of_30(from, to, Months::UsYear) / 360.0,
            1 => days / days_a_year(from, to),
            2 => days / 360.0,
            3 => days / 365.0,
            4 => days_of_30(from, to, Months::Europe) / 360.0,
            _ => return Err(Fault::Number),
        }))
    }),
];

/// Whether the day of this number is a Monday to a Friday. Day 0 was a Saturday.
fn is_weekday(day: i64) -> bool {
    day.rem_euclid(7) > 1
}

/// How many days of a week there are up to this one, itself included.
fn weekdays_until(day: i64) -> i64 {
    day.div_euclid(7) * 5 + (day.rem_euclid(7) - 1).max(0)
}

/// The day with so many of them up to it.
fn weekday(count: i64) -> i64 {
    let before = count.saturating_sub(1);
    before
        .div_euclid(5)
        .saturating_mul(7)
        .saturating_add(before.rem_euclid(5) + 2)
}

fn whole_day(work: &Work, arguments: &[Expr], ix: usize) -> Result<i64, Fault> {
    let day = number(work, arguments, ix)?.value.floor();
    date_of(day).map(|_| day as i64).ok_or(Fault::Number)
}

/// The days of the third argument that would be working days.
fn free_days(work: &Work, arguments: &[Expr]) -> Result<HashSet<i64>, Fault> {
    let given = numbers(work, arguments.get(2..3).unwrap_or_default())?;
    let days = given.iter().map(|day| day.value.floor() as i64);
    Ok(days.filter(|day| is_weekday(*day)).collect())
}

/// Who counts as if every month had 30 days.
#[derive(Clone, Copy, PartialEq)]
enum Months {
    Europe,
    /// `DAYS360`.
    Us,
    /// `YEARFRAC`, for which the end of February is one too late to change the other date.
    UsYear,
}

/// The days between two dates when every month has 30.
fn days_of_30(from: NaiveDate, to: NaiveDate, how: Months) -> f64 {
    let ends_february = |date: NaiveDate| {
        date.month() == 2 && date.succ_opt().is_some_and(|next| next.month() == 3)
    };
    let (mut first, mut last) = (from.day() as i32, to.day() as i32);
    match how {
        Months::Europe => last = last.min(30),
        Months::Us => {
            if ends_february(from) {
                first = 30;
            }
            if first >= 30 {
                last = last.min(30);
            }
        }
        Months::UsYear => {
            if first >= 30 {
                last = last.min(30);
            }
            if ends_february(from) {
                first = 30;
                if ends_february(to) {
                    last = 30;
                }
            }
        }
    }
    let months = (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32;
    f64::from(months * 30 + last - first.min(30))
}

/// How long a year is on average between two dates.
fn days_a_year(from: NaiveDate, to: NaiveDate) -> f64 {
    let is_within_a_year = to.year() == from.year()
        || to.year() == from.year() + 1 && (to.month(), to.day()) <= (from.month(), from.day());
    if is_within_a_year {
        // As long as the one with the 29th of February, if it is in between.
        let leap_day = |year: i32| NaiveDate::from_ymd_opt(year, 2, 29);
        let is_long = if from.year() == to.year() {
            from.leap_year()
        } else {
            [from.year(), to.year()]
                .into_iter()
                .filter_map(leap_day)
                .any(|day| (from..=to).contains(&day))
        };
        return if is_long { 366.0 } else { 365.0 };
    }
    let days = |year: i32| NaiveDate::from_ymd_opt(year, 1, 1).map_or(0.0, day_number);
    let years = f64::from(to.year() - from.year() + 1);
    (days(to.year() + 1) - days(from.year())) / years
}
