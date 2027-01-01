//! Numbers, amounts, shares and dates as people write them in a table, and the way back: what a
//! formula works out is written like the cells it was made from (`1,200 ₫`, `12%`, `23/12/2026`).

use std::sync::Arc;

use chrono::{Datelike as _, Days, NaiveDate, NaiveTime, Timelike as _};

/// A number a cell holds, and how it is written there.
#[derive(Debug, Clone, PartialEq)]
pub struct Number {
    pub value: f64,
    pub look: Look,
}

/// How a number is written.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    pub kind: Kind,
    /// What stands between the thousands.
    pub group: Option<char>,
    /// The decimals are set off by a comma.
    pub comma: bool,
    /// How many decimals it has.
    pub places: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Kind {
    #[default]
    Plain,
    /// `12%` is 0.12.
    Percent,
    /// What stands around the digits, with the space between.
    Money { before: Arc<str>, after: Arc<str> },
    /// Counted in days, the way spreadsheets count them.
    Date(DateLook),
}

/// The order of the parts of a date and what stands between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateLook {
    pub order: Order,
    pub between: char,
    /// `05/09` rather than `5/9`.
    pub padded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    YearFirst,
    DayFirst,
    MonthFirst,
}

impl DateLook {
    /// `2026-12-23`
    pub const ISO: Self = Self {
        order: Order::YearFirst,
        between: '-',
        padded: true,
    };
}

impl Look {
    pub fn date(look: DateLook) -> Self {
        Self {
            kind: Kind::Date(look),
            ..Self::default()
        }
    }

    pub fn is_date(&self) -> bool {
        matches!(self.kind, Kind::Date(_))
    }

    /// The look of the sum or the difference of two numbers.
    pub fn beside(&self, other: &Self) -> Self {
        match (&self.kind, &other.kind) {
            (Kind::Money { .. }, Kind::Money { .. }) => Self {
                places: self.places.max(other.places),
                group: self.group.or(other.group),
                ..self.clone()
            },
            (Kind::Money { .. }, _) => self.clone(),
            (_, Kind::Money { .. }) => other.clone(),
            (Kind::Date(_), _) | (Kind::Percent, Kind::Percent) => self.clone(),
            (_, Kind::Date(_)) => other.clone(),
            _ => self.bare(other),
        }
    }

    /// The look of one number times the other.
    pub fn times(&self, other: &Self) -> Self {
        match (&self.kind, &other.kind) {
            (Kind::Money { .. }, _) | (Kind::Percent, Kind::Percent) => self.clone(),
            (_, Kind::Money { .. }) => other.clone(),
            _ => self.bare(other),
        }
    }

    /// The look of this number in parts of the other.
    pub fn over(&self, other: &Self) -> Self {
        match (&self.kind, &other.kind) {
            (Kind::Money { .. } | Kind::Percent, Kind::Plain) => self.clone(),
            (Kind::Money { .. }, Kind::Percent) => self.clone(),
            _ => self.bare(other),
        }
    }

    /// Only a number, set apart like either of the two.
    fn bare(&self, other: &Self) -> Self {
        Self {
            kind: Kind::Plain,
            group: self.group.or(other.group),
            comma: self.comma || other.comma,
            places: 0,
        }
    }
}

/// How the numbers and dates of one column are to be read where one cell alone could mean two
/// things: `1.200` and `3/4/2026`. The other cells of the column tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Habits {
    pub comma: bool,
    pub order: Order,
}

impl Default for Habits {
    fn default() -> Self {
        Self {
            comma: false,
            order: Order::DayFirst,
        }
    }
}

impl Habits {
    pub fn of<'a>(cells: impl IntoIterator<Item = &'a str>) -> Self {
        let mut habits = Self::default();
        let (mut comma, mut order) = (None, None);
        for cell in cells {
            if comma.is_none() {
                comma = Parts::of(cell).and_then(|parts| {
                    if no_decimals(parts.before, parts.after) {
                        // Whatever sets these apart, it is thousands.
                        return parts.digits.contains('.').then_some(true);
                    }
                    sets_decimals_by_comma(parts.digits)
                });
            }
            if order.is_none() {
                order = date_parts(cell).and_then(|parts| parts.sure_order());
            }
            if comma.is_some() && order.is_some() {
                break;
            }
        }
        habits.comma = comma.unwrap_or(habits.comma);
        habits.order = order.unwrap_or(habits.order);
        habits
    }
}

/// The number `cell` holds. Digits that are a name rather than an amount are none: a phone
/// number or a code with a zero in front, or more digits than a number keeps exactly.
pub fn read(cell: &str, habits: Habits) -> Option<Number> {
    let cell = cell.trim();
    if let Some((value, look)) = read_date(cell, habits.order) {
        return Some(Number {
            value,
            look: Look::date(look),
        });
    }
    let parts = Parts::of(cell)?;
    let whole = parts.digits.split(['.', ',']).next().unwrap_or_default();
    if (whole.len() > 1 && whole.starts_with('0'))
        || parts.digits.bytes().filter(u8::is_ascii_digit).count() > 15
    {
        return None;
    }
    let comma =
        habits.comma || no_decimals(parts.before, parts.after) && parts.digits.contains('.');
    let (mut value, group, comma, places) = read_digits(parts.digits, comma)?;
    if parts.negative {
        value = -value;
    }
    let kind = if parts.percent {
        value /= 100.0;
        Kind::Percent
    } else if parts.before.is_empty() && parts.after.is_empty() {
        Kind::Plain
    } else {
        Kind::Money {
            before: parts.before.into(),
            after: parts.after.into(),
        }
    };
    Some(Number {
        value,
        look: Look {
            kind,
            group,
            comma,
            places,
        },
    })
}

/// `value` written by `look`.
pub fn show(value: f64, look: &Look) -> String {
    match &look.kind {
        Kind::Date(date) => show_date(value, *date).unwrap_or_else(|| plain(value, look)),
        Kind::Percent => {
            let places = look.places.max(2);
            format!("{}%", plain(round(value * 100.0, places), look))
        }
        Kind::Money { before, after } => {
            let places = match (look.places, no_decimals(before, after)) {
                (0, true) => 0,
                (0, false) => 2,
                (places, _) => places,
            };
            let value = round(value, places);
            let digits = if look.places > 0 {
                spaced(&format!("{:.*}", places, value.abs()), look)
            } else {
                plain(value.abs(), look)
            };
            let sign = if value < 0.0 { "-" } else { "" };
            format!("{sign}{before}{digits}{after}")
        }
        Kind::Plain => plain(value, look),
    }
}

/// `value` to `places` decimals, halves away from zero, as a person would round it: 1.005 to
/// 1.01, though the number kept for it is a little less.
pub fn round(value: f64, places: usize) -> f64 {
    let scale = 10f64.powi(places.min(15) as i32);
    let scaled = value * scale;
    if !scaled.is_finite() {
        return value;
    }
    let nudged = scaled + scaled.signum() * scaled.abs() * 1e-15;
    nudged.round() / scale
}

/// Whether two numbers differ only by what they lose on their way, as 0.1 + 0.2 and 0.3 do.
pub fn is_near(a: f64, b: f64) -> bool {
    (a - b).abs() <= a.abs().max(b.abs()) * 1e-15
}

/// The day a date counts as. Spreadsheets count from the end of 1899, so formulas made for one
/// give the same here.
pub fn day_number(date: NaiveDate) -> f64 {
    (date - epoch()).num_days() as f64
}

/// The date of the day `value` counts.
pub fn date_of(value: f64) -> Option<NaiveDate> {
    // The last day with a year of four digits.
    if !(0.0..2_958_466.0).contains(&value) {
        return None;
    }
    epoch().checked_add_days(Days::new(value.floor() as u64))
}

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1899, 12, 30).unwrap_or_default()
}

/// A number as short as it can be said: ten digits at most, unless it is whole.
fn plain(value: f64, look: &Look) -> String {
    let size = value.abs();
    if size >= 1e15 || (size > 0.0 && size < 1e-9) {
        return format!("{value:e}").to_uppercase();
    }
    let before = if size < 1.0 {
        1
    } else {
        size.log10() as usize + 1
    };
    let mut text = format!("{:.*}", 10usize.saturating_sub(before), value);
    if text.contains('.') {
        text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
    }
    if text == "-0" {
        text = "0".into();
    }
    spaced(&text, look)
}

/// Digits as [`plain`] and `format!` write them, set apart the way `look` says.
fn spaced(digits: &str, look: &Look) -> String {
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", digits),
    };
    let (whole, decimals) = digits.split_once('.').unwrap_or((digits, ""));
    let mut out = sign.to_owned();
    for (ix, digit) in whole.chars().enumerate() {
        if let Some(group) = look.group
            && ix > 0
            && (whole.len() - ix) % 3 == 0
        {
            out.push(group);
        }
        out.push(digit);
    }
    if !decimals.is_empty() {
        out.push(if look.comma { ',' } else { '.' });
        out.push_str(decimals);
    }
    out
}

/// A cell that may be a number, taken apart.
struct Parts<'a> {
    negative: bool,
    before: &'a str,
    digits: &'a str,
    after: &'a str,
    percent: bool,
}

/// Units an amount may have in letters. Any other word beside digits makes a cell a text.
const CURRENCIES: [&str; 16] = [
    "đ", "vnđ", "vnd", "usd", "eur", "gbp", "jpy", "cny", "krw", "inr", "sgd", "thb", "aud", "cad",
    "chf", "kr",
];

fn is_currency(unit: &str) -> bool {
    let unit = unit.trim();
    let mut chars = unit.chars();
    match (chars.next(), chars.next()) {
        (Some(sign), None) if "$€£¥₫₩₹₽₺₴₱฿₪₦".contains(sign) => true,
        _ => CURRENCIES.contains(&unit.to_lowercase().as_str()),
    }
}

/// An amount in money that has no part smaller than one, so what is set apart is thousands.
fn no_decimals(before: &str, after: &str) -> bool {
    let unit = format!("{before}{after}").to_lowercase();
    ["₫", "đ", "vnđ", "vnd", "₩", "krw"].contains(&unit.trim())
}

impl<'a> Parts<'a> {
    fn of(cell: &'a str) -> Option<Self> {
        let mut text = cell.trim();
        let mut negative = false;
        if let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            // How accounts write what is owed.
            (negative, text) = (true, inner);
        }
        const MINUS: [char; 2] = ['-', '\u{2212}'];
        if let Some(rest) = text.strip_prefix(MINUS) {
            (negative, text) = (true, rest);
        } else {
            text = text.strip_prefix('+').unwrap_or(text);
        }
        let start = text.find(|c: char| c.is_ascii_digit())?;
        let point = text[..start].ends_with(['.', ',']);
        let (mut before, digits) = text.split_at(start - usize::from(point));
        if let Some(unit) = before.strip_suffix(MINUS) {
            (negative, before) = (true, unit);
        }
        let end = digits.rfind(|c: char| c.is_ascii_digit())? + 1;
        let (digits, after) = digits.split_at(end);
        let percent = after.trim() == "%" && before.is_empty();
        let units = [before, after];
        let known = units
            .iter()
            .all(|unit| unit.trim().is_empty() || is_currency(unit));
        let one = units.iter().any(|unit| unit.trim().is_empty());
        let inside = digits.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, '.' | ',' | ' ' | '\u{a0}' | '\u{202f}' | '\'')
        });
        (inside && (percent || known && one)).then_some(Self {
            negative,
            before,
            digits,
            after: if percent { "" } else { after },
            percent,
        })
    }
}

/// Whether the decimals are set off by a comma, where `digits` leave no doubt.
fn sets_decimals_by_comma(digits: &str) -> Option<bool> {
    let commas = digits.matches(',').count();
    let points = digits.matches('.').count();
    match (commas, points) {
        (0, 0) => None,
        (0, 1) => (!like_thousands(digits, '.')).then_some(false),
        (1, 0) => (!like_thousands(digits, ',')).then_some(true),
        (0, _) => Some(true),
        (_, 0) => Some(false),
        _ => Some(digits.rfind(',') > digits.rfind('.')),
    }
}

/// `1.200`: the one mark in `digits` could be between thousands.
fn like_thousands(digits: &str, mark: char) -> bool {
    digits.split_once(mark).is_some_and(|(whole, rest)| {
        rest.len() == 3 && (1..=3).contains(&whole.len()) && !whole.starts_with('0')
    })
}

/// The value of `digits`, what is between its thousands, whether its decimals follow a comma, and
/// how many there are.
fn read_digits(digits: &str, comma_habit: bool) -> Option<(f64, Option<char>, bool, usize)> {
    let one_mark = digits.matches([',', '.']).count() == 1;
    let comma = match sets_decimals_by_comma(digits) {
        Some(comma) => comma,
        // `1,200` is a thousand and more unless the column says otherwise; `1.200` is not.
        None => one_mark && comma_habit,
    };
    let (group_mark, point) = if comma { ('.', ',') } else { (',', '.') };
    let (whole, decimals) = digits.split_once(point).unwrap_or((digits, ""));
    if !decimals.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let group = whole.chars().find(|c| !c.is_ascii_digit());
    if let Some(group) = group {
        if group == point || (matches!(group, '.' | ',') && group != group_mark) {
            return None;
        }
        let mut parts = whole.split(group);
        let first = parts.next()?;
        let rest_are_thousands =
            parts.all(|part| part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()));
        if !(1..=3).contains(&first.len()) || !rest_are_thousands {
            return None;
        }
    }
    let mut text: String = whole.chars().filter(char::is_ascii_digit).collect();
    if !decimals.is_empty() {
        text.push('.');
        text.push_str(decimals);
    }
    let value = text.parse().ok()?;
    Some((value, group, comma, decimals.len()))
}

/// Three numbers of a date in the order they stand, and what is between them.
struct DateParts {
    parts: [u32; 3],
    between: char,
    padded: bool,
    time: Option<NaiveTime>,
}

fn date_parts(cell: &str) -> Option<DateParts> {
    let cell = cell.trim();
    let (day, time) = match cell.split_once([' ', 'T']) {
        Some((day, time)) => {
            let time = time.trim_end_matches('Z');
            let time = NaiveTime::parse_from_str(time, "%H:%M:%S%.f")
                .or_else(|_| NaiveTime::parse_from_str(time, "%H:%M"))
                .ok()?;
            (day, Some(time))
        }
        None => (cell, None),
    };
    let between = day.chars().find(|c| !c.is_ascii_digit())?;
    if !matches!(between, '-' | '/' | '.') {
        return None;
    }
    let mut texts = day.split(between);
    let texts = [texts.next()?, texts.next()?, texts.next()?, {
        // Nothing may follow the third.
        if texts.next().is_some() {
            return None;
        }
        ""
    }];
    let mut parts = [0; 3];
    let mut padded = false;
    for (part, text) in parts.iter_mut().zip(&texts[..3]) {
        if !matches!(text.len(), 1 | 2 | 4) || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        padded |= text.len() == 2 && text.starts_with('0');
        *part = text.parse().ok()?;
    }
    // The year is written out, at one end.
    let years = [
        texts[0].len() == 4,
        texts[1].len() == 4,
        texts[2].len() == 4,
    ];
    matches!(years, [true, false, false] | [false, false, true]).then_some(DateParts {
        parts,
        between,
        padded: padded || texts[..3].iter().all(|text| text.len() != 1),
        time,
    })
}

impl DateParts {
    /// The order of the parts, where they leave no doubt.
    fn sure_order(&self) -> Option<Order> {
        match self.parts {
            [year, _, _] if year > 31 => Some(Order::YearFirst),
            [day, _, _] if day > 12 => Some(Order::DayFirst),
            [_, day, _] if day > 12 => Some(Order::MonthFirst),
            _ => None,
        }
    }
}

fn read_date(cell: &str, habit: Order) -> Option<(f64, DateLook)> {
    let parts = date_parts(cell)?;
    let order = parts.sure_order().unwrap_or(match habit {
        Order::YearFirst => Order::DayFirst,
        order => order,
    });
    let [a, b, c] = parts.parts;
    let (year, month, day) = match order {
        Order::YearFirst => (a, b, c),
        Order::DayFirst => (c, b, a),
        Order::MonthFirst => (c, a, b),
    };
    let date = NaiveDate::from_ymd_opt(year as i32, month, day)?;
    let time = parts.time.map_or(0.0, |time| {
        f64::from(time.num_seconds_from_midnight()) / 86_400.0
    });
    Some((
        day_number(date) + time,
        DateLook {
            order,
            between: parts.between,
            padded: parts.padded,
        },
    ))
}

fn show_date(value: f64, look: DateLook) -> Option<String> {
    let seconds = (value.fract() * 86_400.0).round() as u32;
    let date = date_of(value)?;
    let (year, month, day) = (date.year(), date.month(), date.day());
    let two = |part: u32| {
        if look.padded {
            format!("{part:02}")
        } else {
            part.to_string()
        }
    };
    let (month, day, between) = (two(month), two(day), look.between);
    let mut text = match look.order {
        Order::YearFirst => format!("{year}{between}{month}{between}{day}"),
        Order::DayFirst => format!("{day}{between}{month}{between}{year}"),
        Order::MonthFirst => format!("{month}{between}{day}{between}{year}"),
    };
    if (1..86_400).contains(&seconds) {
        text += &format!(" {:02}:{:02}", seconds / 3600, seconds / 60 % 60);
        if !seconds.is_multiple_of(60) {
            text += &format!(":{:02}", seconds % 60);
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(cell: &str) -> Option<f64> {
        read(cell, Habits::default()).map(|number| number.value)
    }

    /// A cell read in a column of `cells`, and written again.
    fn again(cell: &str, cells: &[&str]) -> Option<String> {
        let habits = Habits::of(cells.iter().copied());
        read(cell, habits).map(|number| show(number.value, &number.look))
    }

    #[test]
    fn amounts_are_read_as_people_write_them() {
        for (cell, expected) in [
            ("42", 42.0),
            (" -3.5 ", -3.5),
            ("+7", 7.0),
            (".5", 0.5),
            ("1,200", 1200.0),
            ("1,234,567.89", 1_234_567.89),
            ("1.234.567", 1_234_567.0),
            ("1.234,5", 1234.5),
            ("12,5", 12.5),
            ("1.200", 1.2),
            ("0.125", 0.125),
            ("1 200 000", 1_200_000.0),
            ("$1,200.50", 1200.5),
            ("-$5", -5.0),
            ("$-5", -5.0),
            ("(1,250)", -1250.0),
            ("€ 12", 12.0),
            ("500.000 ₫", 500_000.0),
            ("1.250.000đ", 1_250_000.0),
            ("30 VND", 30.0),
            ("12%", 0.12),
            ("12.5 %", 0.125),
        ] {
            let read = value(cell);
            assert!(
                read.is_some_and(|value| (value - expected).abs() < 1e-9),
                "{cell}: {read:?}"
            );
        }
    }

    #[test]
    fn words_codes_and_broken_numbers_stay_texts() {
        for cell in [
            "",
            "-",
            "n/a",
            "3 apples",
            "Q4",
            "12:30",
            "0901234567",
            "007",
            "4111111111111111",
            "1,2,3",
            "1,23,456",
            "1.2.3",
            "192.168.1.1",
            "10-20",
            "$5 €",
            "5%off",
            "v1.2",
        ] {
            assert_eq!(value(cell), None, "{cell}");
        }
    }

    #[test]
    fn column_habits_disambiguate_decimal_and_thousand_separators() {
        let prices = ["1.200.000", "500.000", "45.500"];
        assert_eq!(again("500.000", &prices).as_deref(), Some("500.000"));
        assert_eq!(
            read("500.000", Habits::of(prices)).unwrap().value,
            500_000.0
        );
        assert_eq!(value("500.000"), Some(500.0));
        let shares = ["0,75", "1,250"];
        assert_eq!(read("1,250", Habits::of(shares)).unwrap().value, 1.25);
        // Prices in đồng set the tone for the bare numbers under them.
        let mixed = ["45.000 ₫", "30.000"];
        assert_eq!(read("30.000", Habits::of(mixed)).unwrap().value, 30_000.0);
    }

    #[test]
    fn dates_are_days_whatever_their_order() {
        let day = |cell: &str, cells: &[&str]| {
            let habits = Habits::of(cells.iter().copied());
            date_of(read(cell, habits).unwrap().value)
                .unwrap()
                .to_string()
        };
        assert_eq!(day("2026-12-23", &[]), "2026-12-23");
        assert_eq!(day("23/12/2026", &[]), "2026-12-23");
        assert_eq!(day("12/23/2026", &[]), "2026-12-23");
        assert_eq!(day("3/4/2026", &[]), "2026-04-03");
        assert_eq!(day("3/4/2026", &["12/23/2026"]), "2026-03-04");
        assert_eq!(value("2026-02-30"), None);
        assert_eq!(value("1/2"), None);
        assert_eq!(value("2026-12-23").unwrap(), 46_379.0);
        for cell in [
            "2026-12-23",
            "23/12/2026",
            "5/9/2026",
            "05.09.2026",
            "2026-12-23 08:30",
        ] {
            assert_eq!(again(cell, &[]).as_deref(), Some(cell));
        }
    }

    #[test]
    fn a_result_is_written_like_what_it_came_from() {
        let like =
            |value: f64, cell: &str| show(value, &read(cell, Habits::default()).unwrap().look);
        assert_eq!(like(1234567.0, "1,200"), "1,234,567");
        assert_eq!(like(1234.5, "$1,200.00"), "$1,234.50");
        assert_eq!(like(-9.0, "$1,200.00"), "-$9.00");
        assert_eq!(like(1_700_000.0, "500.000 ₫"), "1.700.000 ₫");
        assert_eq!(like(0.125, "12%"), "12.5%");
        assert_eq!(like(12.5, "1"), "12.5");
        assert_eq!(like(5.0 / 3.0, "1"), "1.666666667");
        assert_eq!(like(0.1 + 0.2, "1"), "0.3");
        assert_eq!(like(1e21, "1"), "1E21");
        assert_eq!(like(-0.0, "1"), "0");
        assert_eq!(like(100_000.0, "1"), "100000");
    }

    #[test]
    fn halves_round_away_from_zero() {
        assert_eq!(round(1.005, 2), 1.01);
        assert_eq!(round(2.5, 0), 3.0);
        assert_eq!(round(-2.5, 0), -3.0);
        assert_eq!(round(1.0049, 2), 1.0);
    }
}
