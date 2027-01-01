//! What someone types into a cell, understood as Excel does.

use super::{
    formula::{self, Checked},
    looks::{self, Look},
    results::Given,
};

/// What someone typed into a cell.
pub(super) enum Entry {
    Empty,
    /// A value and how a number looks, if not plain.
    Value(Given, Look),
    Formula(Checked),
}

impl Entry {
    pub(crate) fn new(typed: &str, is_text: bool, from_1904: bool) -> Result<Self, String> {
        let text = |text: &str| Self::Value(Given::Text(text.to_owned()), Look::Plain);
        if typed.is_empty() {
            return Ok(Self::Empty);
        }
        if let Some(rest) = typed.strip_prefix('\'') {
            return Ok(text(rest));
        }
        if let Some(formula) = typed.strip_prefix('=').filter(|rest| !rest.is_empty()) {
            return Ok(Self::Formula(formula::checked(formula.trim())?));
        }
        if is_text {
            return Ok(text(typed));
        }
        let plain = typed.trim();
        if let Some(number) = number(plain) {
            return Ok(Self::Value(Given::Number(number), Look::Plain));
        }
        if let Some(number) = plain.strip_suffix('%').and_then(number) {
            // 7 / 100 is what Excel gets too, unlike 7 * 0.01.
            return Ok(Self::Value(Given::Number(number / 100.0), Look::Percent));
        }
        if let Some((number, look)) = moment(plain, from_1904) {
            return Ok(Self::Value(Given::Number(number), look));
        }
        Ok(match plain {
            "TRUE" | "FALSE" => Self::Value(Given::Bool(plain == "TRUE"), Look::Plain),
            _ => text(typed),
        })
    }
}

/// A number as programs write it. One with a zero in front or more digits than Excel keeps is a
/// phone number or a code.
fn number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
    let is_digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let is_code = whole.len() > 1 && whole.starts_with('0');
    let is_long = digits.contains('.') && digits.len() > 17 || whole.len() > 15;
    (is_digits(whole) && is_digits(part) && !is_code && !is_long).then(|| text.parse().ok())?
}

/// `2026-12-24`, `2026-12-24 08:30` or `08:30` as Excel counts it.
fn moment(text: &str, from_1904: bool) -> Option<(f64, Look)> {
    let parts = |text: &str, by: char, long: &[usize]| -> Option<Vec<i64>> {
        let parts: Vec<_> = text.split(by).collect();
        let fits = parts.iter().zip(long).all(|(part, long)| {
            part.len() == *long && part.bytes().all(|letter| letter.is_ascii_digit())
        });
        fits.then(|| parts.iter().filter_map(|part| part.parse().ok()).collect())
    };
    let day = |text: &str| match parts(text, '-', &[4, 2, 2])?.as_slice() {
        [year, month, day] => looks::day(*year, *month, *day, from_1904),
        _ => None,
    };
    let clock = |text: &str| {
        let (hour, minute, second) = match parts(text, ':', &[2, 2, 2])?.as_slice() {
            [hour, minute] => (*hour, *minute, 0),
            [hour, minute, second] => (*hour, *minute, *second),
            _ => return None,
        };
        let is_time = hour < 24 && minute < 60 && second < 60;
        is_time.then_some((hour * 3600 + minute * 60 + second) as f64 / 86_400.0)
    };
    if let Some((date, time)) = text.split_once([' ', 'T']) {
        return Some((day(date)? as f64 + clock(time)?, Look::DateTime));
    }
    let date = day(text).map(|day| (day as f64, Look::Date));
    date.or_else(|| Some((clock(text)?, Look::Time)))
}
