//! The functions a formula can call, with the names and the meaning they have in every
//! spreadsheet.

use chrono::{Datelike as _, Months, NaiveDate};

use super::calc::{Value, Work};
use super::formula::{Cells, Expr, Fault};
use super::number::{self, DateLook, Kind, Look, Number, date_of, day_number};
use super::place::{Area, Place};
use super::spread::{Grid, Spread};

mod dates;
mod lists;
mod money;
mod numbers;
mod texts;

type Answer = Result<Value, Fault>;
type One = fn(&Work, &[Expr]) -> Answer;
type Many = fn(&Work, &[Expr]) -> Result<Spread, Fault>;

/// What a function does.
#[derive(Clone, Copy)]
pub(super) enum Run {
    /// It gives one value. For several where it takes one, it is asked again for each.
    One(One),
    /// It gives as many as it finds, and makes of its arguments what it wants.
    Many(Many),
}

/// A function by its name.
#[derive(Clone, Copy)]
pub struct Function {
    name: &'static str,
    run: Run,
}

impl std::fmt::Debug for Function {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

impl PartialEq for Function {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Function {
    /// The function called `name`, in capitals.
    pub fn named(name: &str) -> Option<Self> {
        fn found<T: Copy>(list: &[(&'static str, T)], name: &str) -> Option<(&'static str, T)> {
            let at = list.binary_search_by_key(&name, |(name, _)| name).ok()?;
            Some(list[at])
        }
        let one = ONES.iter().find_map(|list| found(list, name));
        let one = one.map(|(name, run)| (name, Run::One(run)));
        let many = || found(lists::MANY, name).map(|(name, run)| (name, Run::Many(run)));
        let (name, run) = one.or_else(many)?;
        Some(Self { name, run })
    }

    pub fn name(self) -> &'static str {
        self.name
    }

    pub(super) fn how(self) -> Run {
        self.run
    }

    /// The one value it gives.
    pub fn run(self, work: &Work, arguments: &[Expr]) -> Answer {
        match self.run {
            Run::One(run) => run(work, arguments),
            Run::Many(run) => run(work, arguments).map(Spread::only),
        }
    }

    /// It may give more than one value for one each.
    pub fn fills(self, arguments: &[Expr]) -> bool {
        let area = |ix: usize| match arguments.get(ix) {
            Some(Expr::Cells(cells)) => Some(cells.area(super::place::MOST_ROWS)),
            _ => None,
        };
        let is_wide = |area: &Area| area.height() > 1 && area.width() > 1;
        match (self.run, self.name) {
            (Run::One(_), _) => false,
            // Without a row or a column it gives all of them.
            (_, "INDEX") => {
                let all = |ix: usize| match arguments.get(ix) {
                    Some(Expr::Number(at)) => *at == 0.0,
                    Some(Expr::Nothing) => true,
                    Some(_) => false,
                    None => ix == 1 || area(0).is_none_or(|area| is_wide(&area)),
                };
                all(1) || all(2)
            }
            (_, "XLOOKUP") => area(2).is_none_or(|area| is_wide(&area)),
            (_, "ROW") => area(0).is_some_and(|area| area.height() > 1),
            (_, "COLUMN") => area(0).is_some_and(|area| area.width() > 1),
            _ => true,
        }
    }

    /// Its argument at `ix` may be many cells. The others are one value each.
    pub fn takes_cells(self, ix: usize) -> bool {
        match self.name {
            "AND" | "AVERAGE" | "CONCAT" | "CONCATENATE" | "CORREL" | "COUNT" | "COUNTA"
            | "COUNTBLANK" | "GCD" | "GEOMEAN" | "INTERCEPT" | "LCM" | "MAX" | "MEDIAN" | "MIN"
            | "MODE" | "MODE.SNGL" | "OR" | "PRODUCT" | "SLOPE" | "STDEV" | "STDEV.P"
            | "STDEV.S" | "STDEVP" | "SUM" | "SUMPRODUCT" | "SUMSQ" | "TEXTJOIN" | "VAR"
            | "VAR.P" | "VAR.S" | "VARP" | "XOR" => true,
            "COLUMNS" | "COUNTIF" | "INDEX" | "IRR" | "LARGE" | "PERCENTILE" | "PERCENTILE.INC"
            | "QUARTILE" | "QUARTILE.INC" | "ROWS" | "SMALL" => ix == 0,
            "HLOOKUP" | "MATCH" | "RANK" | "RANK.AVG" | "RANK.EQ" | "VLOOKUP" | "XMATCH" => ix == 1,
            "NETWORKDAYS" | "WORKDAY" => ix == 2,
            "TEXTAFTER" | "TEXTBEFORE" => ix == 1,
            "XLOOKUP" => ix == 1 || ix == 2,
            "FORECAST" | "FORECAST.LINEAR" | "LOOKUP" | "NPV" | "SUBTOTAL" => ix > 0,
            "AVERAGEIF" | "SUMIF" => ix != 1,
            "COUNTIFS" => ix.is_multiple_of(2),
            "AVERAGEIFS" | "MAXIFS" | "MINIFS" | "SUMIFS" => ix == 0 || !ix.is_multiple_of(2),
            _ => matches!(self.run, Run::Many(_)),
        }
    }

    /// Its argument at `ix` is one value that Excel does not take from several cells, only from what
    /// a part of a formula gives.
    pub fn wants_values(self, ix: usize) -> bool {
        let is_one = matches!(
            self.name,
            "EDATE"
                | "EOMONTH"
                | "ISEVEN"
                | "ISODD"
                | "MROUND"
                | "NETWORKDAYS"
                | "QUOTIENT"
                | "WEEKNUM"
                | "WORKDAY"
                | "YEARFRAC"
        );
        is_one && !self.takes_cells(ix)
    }

    /// It adds up, counts or looks at cells of the table only, not at what a part of a formula
    /// gives: Excel does not take that there.
    pub fn wants_table(self, ix: usize) -> bool {
        match self.name {
            "COUNTBLANK" | "RANK" | "RANK.AVG" | "RANK.EQ" | "SUBTOTAL" | "COUNTIF"
            | "COUNTIFS" | "SUMIF" | "SUMIFS" | "AVERAGEIF" | "AVERAGEIFS" | "MAXIFS"
            | "MINIFS" => self.takes_cells(ix),
            _ => false,
        }
    }
}

/// The functions that give one value, by name.
const ONES: [&[(&str, One)]; 5] = [
    FUNCTIONS,
    dates::DATES,
    money::MONEY,
    numbers::NUMBERS,
    texts::TEXTS,
];

/// Those of most formulas.
const FUNCTIONS: &[(&str, One)] = &[
    ("ABS", |w, a| {
        let n = number(w, a, 0)?;
        Ok(Value::like(n.value.abs(), n.look))
    }),
    ("AND", |w, a| {
        truths(w, a).map(|all| Value::Bool(all.iter().all(|b| *b)))
    }),
    ("AVERAGE", |w, a| average(&numbers(w, a)?)),
    ("AVERAGEIF", |w, a| average(&chosen_one(w, a)?)),
    ("AVERAGEIFS", |w, a| average(&chosen(w, a)?)),
    ("CEILING", |w, a| stepped(w, a, f64::ceil)),
    ("CONCAT", joined),
    ("CONCATENATE", joined),
    ("COUNT", |w, a| {
        let mut count = 0;
        each(w, a, &mut |value, in_cells| {
            let counts = matches!(value, Value::Number(_))
                || !in_cells && value.as_number().is_ok() && *value != Value::Nothing;
            count += usize::from(counts);
            Ok(())
        })?;
        Ok(whole(count))
    }),
    ("COUNTA", |w, a| {
        let mut count = 0;
        for (ix, argument) in a.iter().enumerate() {
            if !matches!(argument, Expr::Cells(_))
                && argument.is_many()
                && let Grid::Given(spread) = w.grid(a, ix)?
                && !spread.in_table
            {
                count += spread.values.len();
                continue;
            }
            each(w, &a[ix..=ix], &mut |value, _| {
                count += usize::from(*value != Value::Nothing);
                Ok(())
            })?;
        }
        Ok(whole(count))
    }),
    ("COUNTBLANK", |w, a| {
        let mut count = 0;
        each(w, a, &mut |value, _| {
            count += usize::from(value.show().is_empty());
            Ok(())
        })?;
        Ok(whole(count))
    }),
    ("COUNTIF", |w, a| {
        matching(w, a).map(|rows| whole(rows.len()))
    }),
    ("COUNTIFS", |w, a| {
        matching(w, a).map(|rows| whole(rows.len()))
    }),
    ("DATE", |w, a| {
        let part = |ix| number(w, a, ix).map(|n| n.value.floor());
        let (year, month, day) = (part(0)?, part(1)?, part(2)?);
        let first = NaiveDate::from_ymd_opt(year as i32, 1, 1).ok_or(Fault::Number)?;
        // The 14th month is the 2nd of the next year, as everywhere.
        Ok(date(day_number(months_on(first, month - 1.0)?) + day - 1.0))
    }),
    ("DATEDIF", |w, a| {
        let (from, to) = (day(w, a, 0)?, day(w, a, 1)?);
        if from > to {
            return Err(Fault::Number);
        }
        let months = (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32;
        let months = months - i32::from(to.day() < from.day());
        let left = |after: i32| Ok(day_number(to) - day_number(months_on(from, f64::from(after))?));
        Ok(Value::number(
            match text(w, a, 2)?.to_uppercase().as_str() {
                "D" => day_number(to) - day_number(from),
                "M" => f64::from(months),
                "Y" => f64::from(months / 12),
                // What is left once the years, or the months, are taken off.
                "YM" => f64::from(months % 12),
                "MD" => left(months)?,
                "YD" => left(months - months % 12)?,
                _ => return Err(Fault::Value),
            },
        ))
    }),
    ("DAY", |w, a| Ok(Value::number(day(w, a, 0)?.day().into()))),
    ("DAYS", |w, a| {
        Ok(Value::number(
            day_number(day(w, a, 0)?) - day_number(day(w, a, 1)?),
        ))
    }),
    ("EDATE", |w, a| {
        let from = number(w, a, 0)?;
        let to = months_on(day(w, a, 0)?, number(w, a, 1)?.value)?;
        Ok(like_date(day_number(to), &from.look))
    }),
    ("EOMONTH", |w, a| {
        let from = number(w, a, 0)?;
        let next = months_on(day(w, a, 0)?, number(w, a, 1)?.value + 1.0)?;
        let first = next.with_day(1).ok_or(Fault::Number)?;
        Ok(like_date(day_number(first) - 1.0, &from.look))
    }),
    ("FIND", |w, a| found(w, a, false)),
    ("FLOOR", |w, a| stepped(w, a, f64::floor)),
    ("HLOOKUP", |w, a| looked_up(w, a, true)),
    ("IF", |w, a| {
        let holds = one(w, a, 0)?.as_bool()?;
        match a.get(if holds { 1 } else { 2 }) {
            Some(expr) => Ok(w.value(expr)),
            None => Ok(Value::Bool(holds)),
        }
    }),
    ("IFERROR", |w, a| {
        let value = w.value(argument(a, 0)?);
        if matches!(value, Value::Fault(_)) {
            Ok(a.get(1).map_or(Value::Nothing, |expr| w.value(expr)))
        } else {
            Ok(value)
        }
    }),
    ("IFNA", |w, a| {
        let value = w.value(argument(a, 0)?);
        if value == Value::Fault(Fault::Missing) {
            Ok(a.get(1).map_or(Value::Nothing, |expr| w.value(expr)))
        } else {
            Ok(value)
        }
    }),
    ("IFS", |w, a| {
        for pair in a.chunks(2) {
            if w.value(&pair[0]).as_bool()? {
                return Ok(w.value(argument(pair, 1)?));
            }
        }
        Err(Fault::Missing)
    }),
    ("INT", |w, a| {
        let n = number(w, a, 0)?;
        Ok(Value::like(n.value.floor(), n.look))
    }),
    ("ISBLANK", |w, a| {
        Ok(Value::Bool(w.value(argument(a, 0)?) == Value::Nothing))
    }),
    ("ISERROR", |w, a| {
        Ok(Value::Bool(matches!(
            w.value(argument(a, 0)?),
            Value::Fault(_)
        )))
    }),
    ("ISNUMBER", |w, a| {
        Ok(Value::Bool(matches!(
            w.value(argument(a, 0)?),
            Value::Number(_)
        )))
    }),
    ("ISTEXT", |w, a| {
        Ok(Value::Bool(matches!(
            w.value(argument(a, 0)?),
            Value::Text(_)
        )))
    }),
    ("LARGE", |w, a| ranked(w, a, true)),
    ("LEFT", |w, a| {
        let count = if a.len() > 1 { count(w, a, 1)? } else { 1 };
        Ok(Value::text(
            text(w, a, 0)?.chars().take(count).collect::<String>(),
        ))
    }),
    ("LEN", |w, a| Ok(whole(text(w, a, 0)?.chars().count()))),
    ("LN", |w, a| Ok(Value::number(number(w, a, 0)?.value.ln()))),
    ("LOG", |w, a| {
        let base = if a.len() > 1 {
            number(w, a, 1)?.value
        } else {
            10.0
        };
        Ok(Value::number(number(w, a, 0)?.value.log(base)))
    }),
    ("LOG10", |w, a| {
        Ok(Value::number(number(w, a, 0)?.value.log10()))
    }),
    ("LOWER", |w, a| {
        Ok(Value::text(text(w, a, 0)?.to_lowercase()))
    }),
    ("MATCH", |w, a| {
        let wanted = one(w, a, 0)?;
        let near = if a.len() > 2 {
            number(w, a, 2)?.value
        } else {
            1.0
        };
        let among = looked_through(w, a, 1)?;
        position(&wanted, among.values(w), near).map(|at| whole(at + 1))
    }),
    ("MAX", |w, a| Ok(edge(&numbers(w, a)?, f64::max))),
    ("MAXIFS", |w, a| Ok(edge(&chosen(w, a)?, f64::max))),
    ("MEDIAN", |w, a| {
        let mut all = numbers(w, a)?;
        all.sort_by(|a, b| a.value.total_cmp(&b.value));
        let look = look_of(&all);
        let middle = all.len() / 2;
        match all.len() {
            0 => Err(Fault::Number),
            count if count % 2 == 1 => Ok(Value::like(all[middle].value, look)),
            _ => Ok(Value::like(
                (all[middle - 1].value + all[middle].value) / 2.0,
                look,
            )),
        }
    }),
    ("MID", |w, a| {
        let start = count(w, a, 1)?.checked_sub(1).ok_or(Fault::Value)?;
        let count = count(w, a, 2)?;
        let text = text(w, a, 0)?;
        Ok(Value::text(
            text.chars().skip(start).take(count).collect::<String>(),
        ))
    }),
    ("MIN", |w, a| Ok(edge(&numbers(w, a)?, f64::min))),
    ("MINIFS", |w, a| Ok(edge(&chosen(w, a)?, f64::min))),
    ("MOD", |w, a| {
        let (n, by) = (number(w, a, 0)?, number(w, a, 1)?.value);
        if by == 0.0 {
            return Err(Fault::Divide);
        }
        Ok(Value::like(n.value - by * (n.value / by).floor(), n.look))
    }),
    ("MONTH", |w, a| {
        Ok(Value::number(day(w, a, 0)?.month().into()))
    }),
    ("NOT", |w, a| Ok(Value::Bool(!one(w, a, 0)?.as_bool()?))),
    ("NOW", |w, _| {
        use chrono::Timelike as _;
        let time = f64::from(w.now.num_seconds_from_midnight()) / 86_400.0;
        Ok(date(day_number(w.now.date()) + time))
    }),
    ("OR", |w, a| {
        truths(w, a).map(|all| Value::Bool(all.iter().any(|b| *b)))
    }),
    ("PI", |_, _| Ok(Value::number(std::f64::consts::PI))),
    ("POWER", |w, a| {
        Ok(Value::number(
            number(w, a, 0)?.value.powf(number(w, a, 1)?.value),
        ))
    }),
    ("PRODUCT", |w, a| {
        let all = numbers(w, a)?;
        let look = all.iter().skip(1).fold(
            all.first().map(|n| n.look.clone()).unwrap_or_default(),
            |look, n| look.times(&n.look),
        );
        Ok(Value::like(all.iter().map(|n| n.value).product(), look))
    }),
    ("PROPER", |w, a| {
        let mut in_word = false;
        let mut out = String::new();
        for c in text(w, a, 0)?.chars() {
            if in_word {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            in_word = c.is_alphabetic();
        }
        Ok(Value::text(out))
    }),
    ("RIGHT", |w, a| {
        let count = if a.len() > 1 { count(w, a, 1)? } else { 1 };
        let text = text(w, a, 0)?;
        let skip = text.chars().count().saturating_sub(count);
        Ok(Value::text(text.chars().skip(skip).collect::<String>()))
    }),
    ("ROUND", |w, a| {
        rounded(w, a, |value| number::round(value, 0))
    }),
    ("ROUNDDOWN", |w, a| {
        rounded(w, a, |value| steady(value).trunc())
    }),
    ("ROUNDUP", |w, a| {
        rounded(w, a, |value| steady(value).abs().ceil() * value.signum())
    }),
    ("SEARCH", |w, a| found(w, a, true)),
    ("SMALL", |w, a| ranked(w, a, false)),
    ("SQRT", |w, a| {
        Ok(Value::number(number(w, a, 0)?.value.sqrt()))
    }),
    ("SUBSTITUTE", |w, a| {
        let (text, old, new) = (text(w, a, 0)?, text(w, a, 1)?, text(w, a, 2)?);
        if old.is_empty() {
            return Ok(Value::text(text));
        }
        if a.len() < 4 {
            return Ok(Value::text(text.replace(&old, &new)));
        }
        let which = count(w, a, 3)?.checked_sub(1).ok_or(Fault::Value)?;
        Ok(Value::text(match text.match_indices(&old).nth(which) {
            Some((at, _)) => format!("{}{new}{}", &text[..at], &text[at + old.len()..]),
            None => text,
        }))
    }),
    ("SUM", |w, a| Ok(sum(&numbers(w, a)?))),
    ("SUMIF", |w, a| Ok(sum(&chosen_one(w, a)?))),
    ("SUMIFS", |w, a| Ok(sum(&chosen(w, a)?))),
    ("SUMPRODUCT", |w, a| {
        let mut products: Option<((usize, usize), Vec<Number>)> = None;
        for argument in a {
            let spread = w.many(argument);
            let numbers = spread.values.into_iter().map(|value| match value {
                Value::Fault(fault) => Err(fault),
                Value::Number(n) => Ok(n),
                // A text is as good as 0, as everywhere.
                _ => Ok(Number {
                    value: 0.0,
                    look: Look::default(),
                }),
            });
            let numbers = numbers.collect::<Result<Vec<_>, _>>()?;
            products = Some(match products {
                None => (spread.size, numbers),
                Some((size, _)) if size != spread.size => return Err(Fault::Value),
                Some((size, so_far)) => {
                    let products = so_far.iter().zip(&numbers).map(|(a, b)| Number {
                        value: a.value * b.value,
                        look: a.look.times(&b.look),
                    });
                    (size, products.collect())
                }
            });
        }
        products
            .map(|(_, products)| sum(&products))
            .ok_or(Fault::Missing)
    }),
    ("SWITCH", |w, a| {
        let wanted = one(w, a, 0)?;
        let mut rest = &a[1..];
        while let [case, result, more @ ..] = rest {
            if w.value(case).compared(&wanted).is_eq() {
                return Ok(w.value(result));
            }
            rest = more;
        }
        rest.first()
            .map(|other| w.value(other))
            .ok_or(Fault::Missing)
    }),
    ("TEXT", |w, a| {
        let value = one(w, a, 0)?;
        let format = text(w, a, 1)?;
        match value.as_number() {
            Ok(n) => written(n.value, &format)
                .map(Value::text)
                .ok_or(Fault::Value),
            Err(_) => Ok(value),
        }
    }),
    ("TEXTJOIN", |w, a| {
        let between = text(w, a, 0)?;
        let skip_empty = one(w, a, 1)?.as_bool()?;
        let mut parts = Vec::new();
        each(w, &a[2.min(a.len())..], &mut |value, _| {
            let text = value.as_text()?;
            if !(skip_empty && text.is_empty()) {
                parts.push(text);
            }
            Ok(())
        })?;
        Ok(Value::text(parts.join(&between)))
    }),
    ("TODAY", |w, _| Ok(date(day_number(w.now.date())))),
    ("TO_DATE", |w, a| Ok(date(number(w, a, 0)?.value))),
    ("TO_PERCENT", |w, a| {
        let look = Look {
            kind: Kind::Percent,
            ..Look::default()
        };
        Ok(Value::like(number(w, a, 0)?.value, look))
    }),
    ("TRIM", |w, a| {
        let text = text(w, a, 0)?;
        Ok(Value::text(
            text.split_whitespace().collect::<Vec<_>>().join(" "),
        ))
    }),
    ("UPPER", |w, a| {
        Ok(Value::text(text(w, a, 0)?.to_uppercase()))
    }),
    ("VALUE", |w, a| number(w, a, 0).map(Value::Number)),
    ("VLOOKUP", |w, a| looked_up(w, a, false)),
    ("WEEKDAY", |w, a| {
        let day = day(w, a, 0)?.weekday().num_days_from_monday() as i32;
        let kind = match a.len() {
            0 | 1 => 1,
            _ => number(w, a, 1)?.value as i32,
        };
        // The day that is 1, counted from Monday.
        let first = match kind {
            1 => 6,
            2 => 0,
            3 => return Ok(Value::number(day.into())),
            11..=17 => kind - 11,
            _ => return Err(Fault::Number),
        };
        Ok(Value::number(((day - first).rem_euclid(7) + 1).into()))
    }),
    ("YEAR", |w, a| {
        Ok(Value::number(day(w, a, 0)?.year().into()))
    }),
];

// ---- What functions are given ----

fn argument(arguments: &[Expr], ix: usize) -> Result<&Expr, Fault> {
    arguments.get(ix).ok_or(Fault::Missing)
}

/// The argument at `ix`, which must not be a fault.
fn one(work: &Work, arguments: &[Expr], ix: usize) -> Answer {
    match work.value(argument(arguments, ix)?) {
        Value::Fault(fault) => Err(fault),
        value => Ok(value),
    }
}

fn number(work: &Work, arguments: &[Expr], ix: usize) -> Result<Number, Fault> {
    work.value(argument(arguments, ix)?).as_number()
}

/// The number at `ix`, or the usual one when it is left out.
fn optional(work: &Work, arguments: &[Expr], ix: usize, usual: f64) -> Result<f64, Fault> {
    match arguments.get(ix) {
        None | Some(Expr::Nothing) => Ok(usual),
        Some(_) => number(work, arguments, ix).map(|n| n.value),
    }
}

/// How many, or which one.
fn count(work: &Work, arguments: &[Expr], ix: usize) -> Result<usize, Fault> {
    let value = number(work, arguments, ix)?.value;
    if value < 0.0 {
        return Err(Fault::Value);
    }
    Ok(value as usize)
}

fn text(work: &Work, arguments: &[Expr], ix: usize) -> Result<String, Fault> {
    work.value(argument(arguments, ix)?).as_text()
}

fn day(work: &Work, arguments: &[Expr], ix: usize) -> Result<NaiveDate, Fault> {
    date_of(number(work, arguments, ix)?.value).ok_or(Fault::Value)
}

fn area(work: &Work, arguments: &[Expr], ix: usize) -> Result<Area, Fault> {
    match argument(arguments, ix)? {
        Expr::Cells(cells) => work.area(cells).ok_or(Fault::Missing),
        Expr::Fault(fault) => Err(*fault),
        _ => Err(Fault::Value),
    }
}

/// The cells or values of the argument at `ix` to look something up in, up to the end of the
/// table.
fn looked_through(work: &Work, arguments: &[Expr], ix: usize) -> Result<Grid, Fault> {
    match arguments.get(ix) {
        Some(Expr::Cells(_)) => area(work, arguments, ix).map(Grid::Cells),
        _ => work.grid(arguments, ix),
    }
}

/// Every value of `arguments`, cell by cell, and whether it is in one.
fn each(
    work: &Work,
    arguments: &[Expr],
    seen: &mut dyn FnMut(&Value, bool) -> Result<(), Fault>,
) -> Result<(), Fault> {
    for argument in arguments {
        match argument {
            Expr::Cells(cells) => {
                let places = work.area(cells).into_iter().flat_map(Area::places);
                for place in places {
                    seen(work.cell(place), true)?;
                }
            }
            other if other.is_many() => {
                for value in &work.many(other).values {
                    seen(value, true)?;
                }
            }
            other => seen(&work.value(other), false)?,
        }
    }
    Ok(())
}

/// The numbers among `arguments`. Cells with anything else in them are passed over.
fn numbers(work: &Work, arguments: &[Expr]) -> Result<Vec<Number>, Fault> {
    let mut found = Vec::new();
    each(work, arguments, &mut |value, in_cells| {
        match value {
            Value::Number(number) => found.push(number.clone()),
            Value::Fault(fault) => return Err(*fault),
            _ if in_cells => {}
            other => found.push(other.as_number()?),
        }
        Ok(())
    })?;
    Ok(found)
}

fn truths(work: &Work, arguments: &[Expr]) -> Result<Vec<bool>, Fault> {
    let mut found = Vec::new();
    each(work, arguments, &mut |value, in_cells| {
        match value {
            Value::Nothing | Value::Text(_) if in_cells => {}
            other => found.push(other.as_bool()?),
        }
        Ok(())
    })?;
    Ok(found)
}

// ---- What they give ----

fn whole(count: usize) -> Value {
    Value::number(count as f64)
}

fn date(value: f64) -> Value {
    Value::like(value, Look::date(DateLook::ISO))
}

fn like_date(value: f64, look: &Look) -> Value {
    if look.is_date() {
        Value::like(value, look.clone())
    } else {
        date(value)
    }
}

/// The look of numbers taken together.
pub(super) fn look_of(all: &[Number]) -> Look {
    let mut looks = all.iter().map(|n| &n.look);
    let first = looks.next().cloned().unwrap_or_default();
    looks.fold(first, |look, other| look.beside(other))
}

fn sum(all: &[Number]) -> Value {
    Value::like(all.iter().map(|n| n.value).sum(), look_of(all))
}

fn average(all: &[Number]) -> Answer {
    if all.is_empty() {
        return Err(Fault::Divide);
    }
    let total: f64 = all.iter().map(|n| n.value).sum();
    Ok(Value::like(total / all.len() as f64, look_of(all)))
}

/// The smallest or the largest; 0 when there are none, as everywhere.
fn edge(all: &[Number], pick: fn(f64, f64) -> f64) -> Value {
    let value = all.iter().map(|n| n.value).reduce(pick);
    Value::like(value.unwrap_or_default(), look_of(all))
}

fn joined(work: &Work, arguments: &[Expr]) -> Answer {
    let mut out = String::new();
    each(work, arguments, &mut |value, _| {
        out += &value.as_text()?;
        Ok(())
    })?;
    Ok(Value::text(out))
}

/// `value` without what a number loses on its way: 8.299999999999999 back to 8.3.
fn steady(value: f64) -> f64 {
    number::round(value, 9)
}

fn rounded(work: &Work, arguments: &[Expr], round: fn(f64) -> f64) -> Answer {
    let n = number(work, arguments, 0)?;
    let places = if arguments.len() > 1 {
        number(work, arguments, 1)?.value
    } else {
        0.0
    };
    let places = places.trunc().clamp(-15.0, 15.0);
    let scale = 10f64.powi(places as i32);
    let value = round(n.value * scale) / scale;
    let look = Look {
        places: n.look.places.min(places.max(0.0) as usize),
        ..n.look
    };
    Ok(Value::like(value, look))
}

/// To the next multiple of a step.
fn stepped(work: &Work, arguments: &[Expr], round: fn(f64) -> f64) -> Answer {
    let n = number(work, arguments, 0)?;
    let step = optional(work, arguments, 1, 1.0)?;
    if n.value > 0.0 && step < 0.0 {
        return Err(Fault::Number);
    }
    if step == 0.0 {
        return Ok(Value::like(0.0, n.look));
    }
    Ok(Value::like(round(steady(n.value / step)) * step, n.look))
}

/// The first day of the time `months` after `from`, or its last day when that month is shorter.
fn months_on(from: NaiveDate, months: f64) -> Result<NaiveDate, Fault> {
    let count = Months::new(months.abs() as u32);
    if months < 0.0 {
        from.checked_sub_months(count)
    } else {
        from.checked_add_months(count)
    }
    .ok_or(Fault::Number)
}

fn ranked(work: &Work, arguments: &[Expr], largest: bool) -> Answer {
    let mut all = numbers(work, &arguments[..arguments.len().min(1)])?;
    let which = count(work, arguments, 1)?
        .checked_sub(1)
        .ok_or(Fault::Number)?;
    all.sort_by(|a, b| {
        let order = a.value.total_cmp(&b.value);
        if largest { order.reverse() } else { order }
    });
    let look = look_of(&all);
    all.get(which)
        .map(|n| Value::like(n.value, look))
        .ok_or(Fault::Number)
}

/// Where a text stands in another, counted from 1.
fn found(work: &Work, arguments: &[Expr], any_case: bool) -> Answer {
    let (mut wanted, mut inside) = (text(work, arguments, 0)?, text(work, arguments, 1)?);
    if any_case {
        (wanted, inside) = (wanted.to_lowercase(), inside.to_lowercase());
    }
    let from = if arguments.len() > 2 {
        count(work, arguments, 2)?
    } else {
        1
    };
    let skipped = from.checked_sub(1).ok_or(Fault::Value)?;
    let start = inside
        .char_indices()
        .map(|(at, _)| at)
        .chain([inside.len()])
        .nth(skipped)
        .ok_or(Fault::Value)?;
    let at = if any_case {
        let mut wanted = pattern(&wanted);
        wanted.push(Part::Any);
        let mut starts = inside[start..].char_indices().map(|(at, _)| at);
        starts.find(|at| like(&wanted, &inside[start + at..]))
    } else {
        inside[start..].find(&wanted)
    };
    let before = &inside[..start + at.ok_or(Fault::Value)?];
    Ok(whole(before.chars().count() + 1))
}

// ---- Looking something up ----

/// Where `wanted` is among `values`: the very value for `near` 0, or else the last one not past
/// it in cells that go up (1) or down (-1).
fn position<'a>(
    wanted: &Value,
    mut values: impl Iterator<Item = &'a Value>,
    near: f64,
) -> Result<usize, Fault> {
    if near == 0.0 {
        let test = Test::equal(wanted);
        return values
            .position(|value| test.holds(value))
            .ok_or(Fault::Missing);
    }
    let passes = |value: &Value| {
        let order = value.against(wanted);
        if near > 0.0 {
            order.is_gt()
        } else {
            order.is_lt()
        }
    };
    let mut last = None;
    for (ix, value) in values.enumerate() {
        if !same_kind(value, wanted) {
            continue;
        }
        if passes(value) {
            break;
        }
        last = Some(ix);
    }
    last.ok_or(Fault::Missing)
}

fn same_kind(a: &Value, b: &Value) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// VLOOKUP, or HLOOKUP when `across`.
fn looked_up(work: &Work, arguments: &[Expr], across: bool) -> Answer {
    let wanted = one(work, arguments, 0)?;
    let grid = looked_through(work, arguments, 1)?;
    let which = count(work, arguments, 2)?
        .checked_sub(1)
        .ok_or(Fault::Value)?;
    let near = match arguments.get(3) {
        None => true,
        Some(expr) => work.value(expr).as_bool()?,
    };
    let (height, width) = grid.size();
    let near = f64::from(u8::from(near));
    if which >= if across { height } else { width } {
        return Err(Fault::Reference);
    }
    let found = if across {
        let at = position(&wanted, (0..width).map(|col| grid.at(work, 0, col)), near)?;
        grid.at(work, which, at)
    } else {
        let at = position(&wanted, (0..height).map(|row| grid.at(work, row, 0)), near)?;
        grid.at(work, at, which)
    };
    Ok(found.clone())
}

/// Which outcomes of a comparison pass.
type Holds = fn(std::cmp::Ordering) -> bool;

/// What SUMIF and its kin ask of a cell: `Food`, `F*`, `>100`, `<>`.
struct Test {
    holds: Holds,
    /// Whether the test is that a cell is something else.
    not: bool,
    exact: bool,
    value: Value,
}

impl Test {
    fn equal(value: &Value) -> Self {
        Self {
            holds: std::cmp::Ordering::is_eq,
            not: false,
            exact: true,
            value: value.clone(),
        }
    }

    fn of(value: &Value) -> Self {
        use std::cmp::Ordering;
        let Value::Text(text) = value else {
            return Self::equal(value);
        };
        let signs: [(&str, Holds); 6] = [
            ("<>", Ordering::is_eq),
            (">=", Ordering::is_ge),
            ("<=", Ordering::is_le),
            (">", Ordering::is_gt),
            ("<", Ordering::is_lt),
            ("=", Ordering::is_eq),
        ];
        for (sign, holds) in signs {
            if let Some(rest) = text.strip_prefix(sign) {
                return Self {
                    holds,
                    not: sign == "<>",
                    exact: matches!(sign, "<>" | "="),
                    value: Value::of_cell(rest, number::Habits::default()),
                };
            }
        }
        Self::equal(&Value::of_cell(text, number::Habits::default()))
    }

    fn holds(&self, cell: &Value) -> bool {
        let holds = match (&self.value, cell) {
            (Value::Text(pattern), Value::Text(text)) if self.exact => like(
                &self::pattern(&pattern.to_lowercase()),
                &text.to_lowercase(),
            ),
            (Value::Nothing, cell) if self.exact => cell.show().is_empty(),
            (wanted, cell) => same_kind(wanted, cell) && (self.holds)(cell.compared(wanted)),
        };
        holds != self.not
    }
}

/// A part of a pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    /// `*`, any text.
    Any,
    /// `?`, any letter.
    One,
    /// This letter, as `~*` for a star itself.
    Letter(char),
}

fn pattern(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        parts.push(match letter {
            '*' => Part::Any,
            '?' => Part::One,
            '~' => Part::Letter(letters.next_if(|c| "*?~".contains(*c)).unwrap_or('~')),
            letter => Part::Letter(letter),
        });
    }
    parts
}

/// Whether `text` is as `pattern` says.
fn like(pattern: &[Part], text: &str) -> bool {
    let text: Vec<_> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    // The last `*`, and what it stands for so far.
    let mut star = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(Part::Any) => {
                star = Some((p, t));
                p += 1;
            }
            Some(part) if [Part::One, Part::Letter(text[t])].contains(part) => {
                p += 1;
                t += 1;
            }
            _ => match &mut star {
                Some((at, upto)) => {
                    *upto += 1;
                    (p, t) = (*at + 1, *upto);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|part| *part == Part::Any)
}

/// The places, counted within their areas, where every pair of an area and a test holds.
fn matching(work: &Work, pairs: &[Expr]) -> Result<Vec<(usize, usize)>, Fault> {
    let mut found: Option<Vec<(usize, usize)>> = None;
    let mut size = None;
    if pairs.is_empty() {
        return Err(Fault::Missing);
    }
    for pair in pairs.chunks(2) {
        // Tested over all rows there are, so `B:B` and `C:C` go together.
        let area = area(work, pair, 0)?;
        let test = Test::of(&one(work, pair, 1)?);
        if *size.get_or_insert((area.height(), area.width())) != (area.height(), area.width()) {
            return Err(Fault::Value);
        }
        let holds = |(row, col): &(usize, usize)| {
            test.holds(work.cell(Place::new(area.from.row + row, area.from.col + col)))
        };
        found = Some(match found {
            Some(mut places) => {
                places.retain(holds);
                places
            }
            None => (0..area.height())
                .flat_map(|row| (0..area.width()).map(move |col| (row, col)))
                .filter(holds)
                .collect(),
        });
    }
    Ok(found.unwrap_or_default())
}

/// The numbers of the area `from` that lie where the tests hold.
fn numbers_at(work: &Work, from: &Expr, at: &[(usize, usize)]) -> Result<Vec<Number>, Fault> {
    let Expr::Cells(cells) = from else {
        return Err(Fault::Value);
    };
    let corner = match cells {
        Cells::One(cell) => cell.place,
        _ => work.area(cells).ok_or(Fault::Missing)?.from,
    };
    let mut found = Vec::new();
    for (row, col) in at {
        match work.cell(Place::new(corner.row + row, corner.col + col)) {
            Value::Number(number) => found.push(number.clone()),
            Value::Fault(fault) => return Err(*fault),
            _ => {}
        }
    }
    Ok(found)
}

/// What SUMIF adds up: the tested cells, or those beside them.
fn chosen_one(work: &Work, arguments: &[Expr]) -> Result<Vec<Number>, Fault> {
    let at = matching(work, &arguments[..arguments.len().min(2)])?;
    numbers_at(
        work,
        arguments.get(2).unwrap_or(argument(arguments, 0)?),
        &at,
    )
}

/// What SUMIFS adds up: the first argument, where the pairs after it hold.
fn chosen(work: &Work, arguments: &[Expr]) -> Result<Vec<Number>, Fault> {
    let from = argument(arguments, 0)?;
    let at = matching(work, &arguments[1..])?;
    numbers_at(work, from, &at)
}

// ---- Writing a number the way TEXT is told to ----

/// `value` by `format`: `0.00`, `#,##0`, `0%`, `$#,##0.00`, `dd/mm/yyyy`.
fn written(value: f64, format: &str) -> Option<String> {
    let lower = format.to_lowercase();
    if lower.contains(['y', 'd']) || lower.contains("mmm") {
        return written_date(value, &lower);
    }
    let digit = |c: char| matches!(c, '0' | '#');
    let (start, end) = (format.find(digit)?, format.rfind(digit)? + 1);
    let (before, digits, after) = (&format[..start], &format[start..end], &format[end..]);
    let places = digits
        .split_once('.')
        .map_or(0, |(_, decimals)| decimals.len());
    let look = Look {
        kind: Kind::Money {
            before: "".into(),
            after: "".into(),
        },
        group: digits.contains(',').then_some(','),
        comma: false,
        places,
    };
    let value = if after.contains('%') {
        value * 100.0
    } else {
        value
    };
    let number = number::show(number::round(value.abs(), places), &look);
    let sign = if number::round(value, places) < 0.0 {
        "-"
    } else {
        ""
    };
    Some(format!("{sign}{before}{number}{after}"))
}

fn written_date(value: f64, format: &str) -> Option<String> {
    let date = date_of(value)?;
    let mut out = String::new();
    let mut rest = format;
    while let Some(first) = rest.chars().next() {
        let len = rest
            .chars()
            .take_while(|c| *c == first)
            .map(char::len_utf8)
            .sum();
        let part = match (first, len) {
            ('y', 1..=2) => format!("{:02}", date.year() % 100),
            ('y', _) => date.year().to_string(),
            ('m', 1) => date.month().to_string(),
            ('m', 2) => format!("{:02}", date.month()),
            ('m', 3) => date.format("%b").to_string(),
            ('m', _) => date.format("%B").to_string(),
            ('d', 1) => date.day().to_string(),
            ('d', 2) => format!("{:02}", date.day()),
            ('d', 3) => date.format("%a").to_string(),
            ('d', _) => date.format("%A").to_string(),
            _ => rest[..len].to_owned(),
        };
        out += &part;
        rest = &rest[len..];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_are_found_by_name() {
        assert!(
            ONES.iter()
                .all(|list| list.is_sorted_by_key(|(name, _)| *name))
        );
        assert!(lists::MANY.is_sorted_by_key(|(name, _)| *name));
        assert!(Function::named("SUM").is_some() && Function::named("NOSUCH").is_none());
    }

    #[test]
    fn patterns_stand_for_any_text() {
        for (wanted, text, holds) in [
            ("food", "food", true),
            ("f*", "food", true),
            ("*o*d", "food", true),
            ("f??d", "food", true),
            ("f?d", "food", false),
            ("*", "", true),
            ("a*b", "ab c", false),
            ("a~*b", "a*b", true),
            ("a~*b", "axb", false),
            ("~a~", "~a~", true),
        ] {
            assert_eq!(like(&pattern(wanted), text), holds, "{wanted} {text}");
        }
    }

    #[test]
    fn a_format_says_how_a_number_is_written() {
        for (value, format, expected) in [
            (1234.5, "0.00", "1234.50"),
            (1234567.0, "#,##0", "1,234,567"),
            (0.256, "0%", "26%"),
            (0.256, "0.0%", "25.6%"),
            (-1234.5, "$#,##0.00", "-$1,234.50"),
            (46_379.0, "dd/mm/yyyy", "23/12/2026"),
            (46_379.0, "ddd d mmm", "Wed 23 Dec"),
        ] {
            assert_eq!(
                written(value, format).as_deref(),
                Some(expected),
                "{format}"
            );
        }
        assert_eq!(written(1.0, "general"), None);
    }
}
