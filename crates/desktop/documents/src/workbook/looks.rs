//! What a number in a cell stands for. A date, a time and a percentage are plain numbers in the
//! file; only the cell's format tells them apart.

use std::collections::HashMap;

use crate::package::{child, children, tree, value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Look {
    #[default]
    Plain,
    Percent,
    Date,
    Time,
    DateTime,
    /// Hours that go on past a day.
    Elapsed,
}

/// The look of each cell format, by its place in the list cells refer to.
pub(super) fn of_styles(styles: &str) -> Vec<Look> {
    let Some(styles) = tree(styles) else {
        return Vec::new();
    };
    let root = styles.root_element();
    let own: HashMap<u32, &str> = child(root, "numFmts")
        .into_iter()
        .flat_map(|formats| children(formats, "numFmt").collect::<Vec<_>>())
        .filter_map(|format| {
            let id = value(format, "numFmtId")?.parse().ok()?;
            Some((id, value(format, "formatCode")?))
        })
        .collect();
    let Some(cells) = child(root, "cellXfs") else {
        return Vec::new();
    };
    let looks = children(cells, "xf").map(|look| {
        let id = value(look, "numFmtId").and_then(|id| id.parse().ok());
        let id = id.unwrap_or(0);
        own.get(&id)
            .map_or_else(|| built_in(id), |code| of_code(code))
    });
    looks.collect()
}

/// Whether each cell format takes whatever is typed for text.
pub(super) fn texts(styles: &str) -> Vec<bool> {
    let Some(styles) = tree(styles) else {
        return Vec::new();
    };
    let root = styles.root_element();
    let own = child(root, "numFmts").into_iter();
    let own = own.flat_map(|formats| children(formats, "numFmt"));
    let own = own.filter(|format| value(*format, "formatCode") == Some("@"));
    let own: Vec<_> = own.filter_map(|format| value(format, "numFmtId")).collect();
    let cells = child(root, "cellXfs").into_iter();
    let looks = cells.flat_map(|cells| children(cells, "xf"));
    let looks =
        looks.map(|look| value(look, "numFmtId").is_some_and(|id| id == "49" || own.contains(&id)));
    looks.collect()
}

/// The formats every Excel has, which files name only by number.
fn built_in(id: u32) -> Look {
    match id {
        9 | 10 => Look::Percent,
        14..=17 | 27..=31 | 36 | 50..=54 | 57 | 58 => Look::Date,
        18..=21 | 32..=35 | 45 | 47 | 55 | 56 => Look::Time,
        22 => Look::DateTime,
        46 => Look::Elapsed,
        _ => Look::Plain,
    }
}

fn of_code(code: &str) -> Look {
    let mut letters = String::new();
    let mut code = code.chars();
    while let Some(letter) = code.next() {
        match letter {
            // What follows is for negative numbers.
            ';' => break,
            '"' => drop(code.by_ref().find(|letter| *letter == '"')),
            '\\' | '_' | '*' => drop(code.next()),
            '[' => {
                let inside: String = code.by_ref().take_while(|letter| *letter != ']').collect();
                let inside = inside.to_ascii_lowercase();
                if !inside.is_empty() && inside.chars().all(|l| matches!(l, 'h' | 'm' | 's')) {
                    return Look::Elapsed;
                }
            }
            letter => letters.push(letter.to_ascii_lowercase()),
        }
    }
    let letters = letters
        .replace("am/pm", "h")
        .replace("a/p", "h")
        .replace("general", "");
    let has = |any: &[char]| letters.contains(any);
    let time = has(&['h', 's']);
    let date = has(&['y', 'd']) || (has(&['m']) && !time);
    match (date, time) {
        (true, true) => Look::DateTime,
        (true, false) => Look::Date,
        (false, true) => Look::Time,
        _ if has(&['%']) => Look::Percent,
        _ => Look::Plain,
    }
}

impl Look {
    pub(crate) fn shown(self, value: &str, from_1904: bool) -> String {
        let Ok(number) = value.parse::<f64>() else {
            return value.to_owned();
        };
        if self == Self::Percent {
            return format!("{}%", rounded(number * 100.0));
        }
        // The last day Excel knows is in the year 9999.
        if self == Self::Plain || !(0.0..2_958_466.0).contains(&number) {
            return rounded(number);
        }
        let seconds = (number * 86_400.0).round() as i64;
        let (days, second) = (seconds / 86_400, seconds % 86_400);
        let clock = |hours: i64| {
            let (minute, second) = (second / 60 % 60, second % 60);
            match second {
                0 => format!("{hours:02}:{minute:02}"),
                _ => format!("{hours:02}:{minute:02}:{second:02}"),
            }
        };
        match self {
            Self::Elapsed => clock(days * 24 + second / 3600),
            Self::Time => clock(second / 3600),
            Self::DateTime if second != 0 => {
                format!("{} {}", date(days, from_1904), clock(second / 3600))
            }
            _ => date(days, from_1904),
        }
    }
}

/// The date of a day by its number, as year-month-day.
fn date(day: i64, from_1904: bool) -> String {
    // Excel counts from the first of January 1900 and takes that year for a leap year.
    let since_1970 = match day {
        day if from_1904 => day - 24_107,
        day if day < 60 => day - 25_568,
        day => day - 25_569,
    };
    // From days to a date by the calendar's cycle of 400 years, with years that end in February.
    let shifted = since_1970 + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The number of a day, or `None` for one that was not, or that Excel does not count.
pub(super) fn day(year: i64, month: i64, day: i64, from_1904: bool) -> Option<i64> {
    let years = year - i64::from(month <= 2);
    let (era, of_era) = (years.div_euclid(400), years.rem_euclid(400));
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let since_1970 = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    let number = since_1970 + if from_1904 { 24_107 } else { 25_569 };
    let is_counted = number > if from_1904 { 0 } else { 60 };
    (is_counted && date(number, from_1904) == format!("{year:04}-{month:02}-{day:02}"))
        .then_some(number)
}

/// A number as Excel shows it whole: 15 digits, without what counting in binary leaves behind.
fn rounded(number: f64) -> String {
    let near: f64 = format!("{number:.14e}").parse().unwrap_or(number);
    if near != 0.0 && !(1e-9..1e16).contains(&near.abs()) {
        return format!("{near:e}").to_uppercase();
    }
    format!("{near}")
}

/// A number written by a program, without the digits it did not mean.
pub(crate) fn plain_number(text: &str) -> String {
    text.trim()
        .parse()
        .map_or_else(|_| text.trim().to_owned(), rounded)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: a day off by one around the leap day Excel made up, a price in a red
    // format taken for a date, minutes for months.
    #[test]
    fn number_format_classifies_codes_and_formats_dates_times_and_values() {
        for (code, look) in [
            ("General", Look::Plain),
            ("#,##0 \"đồng\";[Red]-#,##0", Look::Plain),
            ("[$-42A]dd/mm/yyyy", Look::Date),
            ("d \"tháng\" m", Look::Date),
            ("mmm-yy", Look::Date),
            ("mm:ss", Look::Time),
            ("h:mm AM/PM", Look::Time),
            ("[h]:mm:ss", Look::Elapsed),
            ("yyyy-mm-dd hh:mm", Look::DateTime),
            ("0.0%", Look::Percent),
            ("[Red]0.00", Look::Plain),
        ] {
            assert_eq!(of_code(code), look, "{code}");
        }
        let shown = |look: Look, value: &str| look.shown(value, false);
        assert_eq!(shown(Look::Date, "1"), "1900-01-01");
        assert_eq!(shown(Look::Date, "59"), "1900-02-28");
        assert_eq!(shown(Look::Date, "61"), "1900-03-01");
        assert_eq!(shown(Look::Date, "46380"), "2026-12-24");
        assert_eq!(Look::Date.shown("44918", true), "2026-12-24");
        assert_eq!(
            shown(Look::DateTime, "46380.354166666664"),
            "2026-12-24 08:30"
        );
        assert_eq!(shown(Look::Time, "0.99999999"), "00:00");
        assert_eq!(shown(Look::Elapsed, "1.5"), "36:00");
        assert_eq!(shown(Look::Percent, "0.125"), "12.5%");
        assert_eq!(shown(Look::Percent, "0.07"), "7%");
        assert_eq!(shown(Look::Plain, "0.30000000000000004"), "0.3");
        assert_eq!(shown(Look::Plain, "15000000"), "15000000");
        assert_eq!(shown(Look::Plain, "1.2E+30"), "1.2E30");
        assert_eq!(shown(Look::Date, "-5"), "-5");
        for from_1904 in [false, true] {
            for number in [61, 20_000, 45_351, 46_380, 73_051] {
                let shown = Look::Date.shown(&number.to_string(), from_1904);
                let part = |at: std::ops::Range<usize>| shown[at].parse().unwrap();
                let back = day(part(0..4), part(5..7), part(8..10), from_1904);
                assert_eq!(back, Some(number), "{shown}");
            }
        }
        assert_eq!(day(2026, 2, 29, false), None);
    }
}
