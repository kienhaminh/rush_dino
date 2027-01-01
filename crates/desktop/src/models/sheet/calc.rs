//! Works out the formulas of a table: each after the ones it reads, however long that chain is.

use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::Arc;

use chrono::NaiveDateTime;

use super::fills::Fills;
use super::formula::{self, Cells, Expr, Fault, Operator, is_formula};
use super::number::{self, Habits, Kind, Look, Number, round};
use super::place::{Area, Block, MOST_COLUMNS, MOST_ROWS, Place};
use super::spread::{Spread, negated, percent};
use super::{Sheet, functions};

/// What a cell holds or a formula gives.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Nothing,
    Number(Number),
    Text(Arc<str>),
    Bool(bool),
    Fault(Fault),
}

impl Value {
    pub fn number(value: f64) -> Self {
        Self::like(value, Look::default())
    }

    pub fn like(value: f64, look: Look) -> Self {
        if value.is_finite() {
            Self::Number(Number { value, look })
        } else {
            Self::Fault(Fault::Number)
        }
    }

    pub fn text(text: impl Into<Arc<str>>) -> Self {
        Self::Text(text.into())
    }

    /// What a cell with `raw` in it holds, unless that is a formula.
    pub fn of_cell(raw: &str, habits: Habits) -> Self {
        let text = raw.trim();
        if text.is_empty() {
            return Self::Nothing;
        }
        if let Some(number) = number::read(text, habits) {
            return Self::Number(number);
        }
        if text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false") {
            return Self::Bool(text.len() == 4);
        }
        match Fault::of_sign(text) {
            Some(fault) => Self::Fault(fault),
            None => Self::text(raw),
        }
    }

    /// As it stands in a cell.
    pub fn show(&self) -> String {
        match self {
            Self::Nothing => String::new(),
            Self::Number(number) => number::show(number.value, &number.look),
            Self::Text(text) => text.to_string(),
            Self::Bool(value) => if *value { "TRUE" } else { "FALSE" }.to_owned(),
            Self::Fault(fault) => fault.sign().to_owned(),
        }
    }

    /// As a number to count with: an empty cell is 0, and a text that reads as a number is one.
    pub fn as_number(&self) -> Result<Number, Fault> {
        let plain = |value| Number {
            value,
            look: Look::default(),
        };
        match self {
            Self::Nothing => Ok(plain(0.0)),
            Self::Bool(value) => Ok(plain(f64::from(u8::from(*value)))),
            Self::Number(number) => Ok(number.clone()),
            Self::Text(text) => number::read(text, Habits::default())
                .or_else(|| text.trim().parse().ok().map(plain))
                .ok_or(Fault::Value),
            Self::Fault(fault) => Err(*fault),
        }
    }

    pub fn as_bool(&self) -> Result<bool, Fault> {
        match self {
            Self::Bool(value) => Ok(*value),
            Self::Text(text) if text.eq_ignore_ascii_case("true") => Ok(true),
            Self::Text(text) if text.eq_ignore_ascii_case("false") => Ok(false),
            other => other.as_number().map(|number| number.value != 0.0),
        }
    }

    pub fn as_text(&self) -> Result<String, Fault> {
        match self {
            Self::Fault(fault) => Err(*fault),
            other => Ok(other.show()),
        }
    }

    /// Which comes first: numbers, then texts whatever their case, then TRUE and FALSE. An empty
    /// cell is as good as a 0 or an empty text.
    pub fn against(&self, other: &Self) -> Ordering {
        let class = |value: &Self| match value {
            Self::Nothing => 0,
            Self::Number(_) => 1,
            Self::Text(_) => 2,
            Self::Bool(_) => 3,
            Self::Fault(_) => 4,
        };
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.value.total_cmp(&b.value),
            (Self::Nothing, Self::Number(b)) => 0.0f64.total_cmp(&b.value),
            (Self::Number(a), Self::Nothing) => a.value.total_cmp(&0.0),
            (Self::Text(a), Self::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Self::Nothing, Self::Text(b)) if b.is_empty() => Ordering::Equal,
            (Self::Text(a), Self::Nothing) if a.is_empty() => Ordering::Equal,
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            _ => class(self).cmp(&class(other)),
        }
    }

    /// The same as a person sees it, to whom 0.1 + 0.2 is 0.3.
    pub fn compared(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) if number::is_near(a.value, b.value) => {
                Ordering::Equal
            }
            _ => self.against(other),
        }
    }
}

impl From<Result<Self, Fault>> for Value {
    fn from(result: Result<Self, Fault>) -> Self {
        result.unwrap_or_else(Self::Fault)
    }
}

/// What the formulas of a table give, by the cells it stands in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Results {
    values: HashMap<Place, Value>,
    fills: Fills,
}

impl Results {
    pub fn get(&self, place: Place) -> Option<&Value> {
        self.values.get(&place)
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (Place, &Value)> {
        self.values.iter().map(|(place, value)| (*place, value))
    }

    /// The cells that hold what one formula gives, when `place` is among them and there are
    /// several. The first is the formula's own.
    pub fn filled(&self, place: Place) -> Option<Area> {
        self.fills.around(place)
    }

    /// All areas formulas fill, from the top.
    pub fn fills(&self) -> impl Iterator<Item = Area> {
        self.fills.iter()
    }

    /// How many rows and columns `sheet` has with those formulas fill.
    pub fn size(&self, sheet: &Sheet) -> (usize, usize) {
        self.fills.reach((sheet.len(), sheet.width()))
    }

    /// Forgets the formulas `keep` does not hold for.
    pub(super) fn retain(&mut self, keep: impl Fn(&Value) -> bool) {
        self.values.retain(|_, value| keep(value));
    }
}

/// How many cells reading a formula counts as.
const READING: usize = 30;
/// And working one out once more, as others turned out to fill cells it reads.
const REPEATING: usize = 300;

/// A table being worked out.
pub struct Work<'a> {
    sheet: &'a Sheet,
    pub(super) now: NaiveDateTime,
    /// How each column writes its numbers.
    habits: Vec<OnceCell<Habits>>,
    /// The cells of a column that are no formulas, read once.
    columns: Vec<OnceCell<Vec<Value>>>,
    formulas: HashMap<Place, Result<Expr, Fault>>,
    /// The rows with a formula, by column and in order.
    rows: Vec<Vec<usize>>,
    /// The formula being worked out.
    pub(super) own: Place,
    /// How many rows and columns there are with those formulas fill.
    size: (usize, usize),
    done: HashMap<Place, Value>,
    /// The cells formulas fill, and those they filled the last time round: whoever reads one of
    /// those waits for its formula.
    fills: Fills,
    expected: Fills,
    /// Formulas that fill other cells each time round, as they read what they fill.
    circles: HashSet<Place>,
    /// The rows, by column, of formulas nothing is known about here, and so neither about what
    /// reads them.
    unknown: BTreeMap<usize, BTreeSet<usize>>,
    /// Areas without a formula left to work out.
    settled: HashSet<Area>,
    /// What functions of one area gave, as `=B2/SUM(B:B)` asks for the same sum in every row.
    known: RefCell<HashMap<(&'static str, Area), Value>>,
    /// Cells looked at so far, and how many are too many.
    read: Cell<usize>,
    limit: usize,
}

impl Sheet {
    /// What every formula gives at the time `now`. `None` once more than `limit` cells were
    /// looked at, for the caller to do it again where it holds nothing up.
    pub fn calculate(&self, now: NaiveDateTime, limit: usize) -> Option<Results> {
        let mut work = Work {
            sheet: self,
            now,
            habits: vec![OnceCell::new(); self.width()],
            columns: vec![OnceCell::new(); self.width()],
            formulas: HashMap::new(),
            rows: vec![Vec::new(); self.width()],
            own: Place::default(),
            size: (self.len(), self.width()),
            done: HashMap::new(),
            fills: Fills::default(),
            expected: Fills::default(),
            circles: HashSet::new(),
            unknown: BTreeMap::new(),
            settled: HashSet::new(),
            known: RefCell::default(),
            read: Cell::new(0),
            limit,
        };
        for (row, cells) in self.rows().enumerate() {
            for (col, cell) in cells.iter().enumerate() {
                if is_formula(cell) {
                    work.formulas
                        .insert(Place::new(row, col), formula::read(cell));
                    work.rows[col].push(row);
                    work.read.set(work.read.get() + READING);
                }
            }
            if work.is_late() {
                return None;
            }
        }
        let mut places: Vec<_> = work.formulas.keys().copied().collect();
        places.sort_unstable();
        work.lay_out(&places)?;
        for place in places {
            work.settle(place)?;
        }
        Some(Results {
            values: work.done,
            fills: work.fills,
        })
    }

    /// How the column at `col` writes its numbers and dates.
    pub fn habits(&self, col: usize) -> Habits {
        Habits::of(self.rows().filter_map(|row| Some(row.get(col)?.as_str())))
    }
}

/// What there is to say about many cells at once.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// How many cells are not empty.
    pub count: usize,
    /// The sum and the average of the numbers among them, if there are two or more.
    pub numbers: Option<(Value, Value)>,
}

impl Sheet {
    pub fn summary(&self, block: &Block, results: &Results) -> Summary {
        let mut count = 0;
        let mut numbers = Vec::new();
        let (_, width) = results.size(self);
        for col in block.cols.clone().take_while(|col| *col < width) {
            let habits = self.habits(col);
            for row in &block.rows {
                match self.value(Place::new(*row, col), results, habits) {
                    Value::Nothing => {}
                    Value::Number(number) => {
                        count += 1;
                        numbers.push(number);
                    }
                    _ => count += 1,
                }
            }
        }
        // The sum of dates or of years says nothing.
        let adds_up = numbers.len() > 1 && !numbers.iter().any(|n| n.look.is_date());
        Summary {
            count,
            numbers: adds_up.then(|| {
                let mut look = functions::look_of(&numbers);
                // Prices and counts together are neither.
                if numbers.iter().any(|n| n.look.kind != numbers[0].look.kind) {
                    look.kind = Kind::Plain;
                }
                let sum: f64 = numbers.iter().map(|n| n.value).sum();
                // For a glance, so not to ten digits.
                let average = sum / numbers.len() as f64;
                let average = match average.abs() {
                    size if size >= 1.0 => round(average, 2),
                    size if size >= 0.01 => round(average, 4),
                    _ => average,
                };
                (Value::like(sum, look.clone()), Value::like(average, look))
            }),
        }
    }
}

impl Work<'_> {
    /// Finds out which cells the formulas among `places` fill. That changes what others read, and
    /// so perhaps how much those fill: it goes round until it stays the same.
    fn lay_out(&mut self, places: &[Place]) -> Option<()> {
        let is_many = |place: &&Place| matches!(&self.formulas[place], Ok(expr) if expr.is_many());
        let many: Vec<_> = places.iter().filter(is_many).copied().collect();
        // What was filled in each round, by hash: many rounds of it would take much memory.
        let hashes = RandomState::new();
        let mut before = HashSet::new();
        let mut rounds = 0;
        loop {
            for place in &many {
                self.settle(*place)?;
            }
            if self.fills == self.expected {
                return Some(());
            }
            // Each round is right about one more in a row of them. When there are more rounds, or
            // one is as before, some fill what they read.
            rounds += 1;
            if !before.insert(hashes.hash_one(&self.fills)) || rounds > many.len() + 1 {
                let (now, last) = (&self.fills, &self.expected);
                let differ = many.iter().filter(|at| now.from(**at) != last.from(**at));
                self.circles.extend(differ);
            }
            // Two rounds are what a table with such formulas takes.
            if rounds > 1 && self.has_read(many.len() * REPEATING) {
                return None;
            }
            self.expected = std::mem::take(&mut self.fills);
            self.size = self.expected.reach((self.sheet.len(), self.sheet.width()));
            self.done.clear();
            self.unknown.clear();
            self.settled.clear();
            self.known.get_mut().clear();
        }
    }

    /// Works out the formula at `place`, and first those it reads.
    fn settle(&mut self, place: Place) -> Option<()> {
        let mut waiting = vec![place];
        let mut on_the_way = HashSet::new();
        while let Some(&place) = waiting.last() {
            if self.done.contains_key(&place) {
                waiting.pop();
                continue;
            }
            if self.is_late() {
                return None;
            }
            self.own = place;
            let spread = match &self.formulas[&place] {
                Err(fault) => Spread::one(Value::Fault(*fault)),
                Ok(expr) => {
                    let mut needed = Vec::new();
                    let mut settled = Vec::new();
                    let mut is_known = !expr.is_unknown();
                    expr.cells(&mut |cells| {
                        let area = cells.area(self.size.0);
                        let before = needed.len();
                        self.unsettled(area, &mut needed);
                        if needed.len() == before && !area.is_one() {
                            settled.push(area);
                        }
                        is_known &= !self.reads_unknown(area);
                    });
                    self.settled.extend(settled);
                    if !needed.is_empty() {
                        if on_the_way.insert(place) {
                            waiting.extend(needed);
                            continue;
                        }
                        // Back here, and what it needs still waits for it.
                        Spread::one(Value::Fault(Fault::Circle))
                    } else if !is_known {
                        Spread::one(Value::Fault(Fault::Name))
                    } else if self.circles.contains(&place) {
                        Spread::one(Value::Fault(Fault::Circle))
                    } else {
                        self.many(expr)
                    }
                }
            };
            let value = self.lay(place, spread);
            if value == Value::Fault(Fault::Name) {
                self.unknown.entry(place.col).or_default().insert(place.row);
            }
            self.done.insert(place, value);
            waiting.pop();
        }
        (!self.is_late()).then_some(())
    }

    /// Whether some cell in `area` holds what is not known here.
    fn reads_unknown(&self, area: Area) -> bool {
        let mut columns = self.unknown.range(area.cols());
        columns.any(|(_, rows)| rows.range(area.rows()).next().is_some())
    }

    /// Counts what took as long as looking at so many cells. Whether that is too long already, so
    /// that what comes of it is not used.
    pub(super) fn has_read(&self, cells: usize) -> bool {
        self.read.set(self.read.get() + cells);
        self.is_late()
    }

    fn is_late(&self) -> bool {
        self.read.get() > self.limit
    }

    /// Whether the cell at `place` adds up a part of the cells around it.
    pub(super) fn is_subtotal(&self, place: Place) -> bool {
        fn is_one(expr: &Expr) -> bool {
            let mut found =
                matches!(expr, Expr::Call(function, _) if function.name() == "SUBTOTAL");
            expr.inner(&mut |inner| found = found || is_one(inner));
            found
        }
        matches!(self.formulas.get(&place), Some(Ok(expr)) if is_one(expr))
    }

    /// Lets what a formula gives fill the cells from its own on. Returns what its own holds.
    fn lay(&mut self, place: Place, spread: Spread) -> Value {
        let first = |spread: Spread| spread.values.into_iter().next().unwrap_or(Value::Nothing);
        let (height, width) = spread.used();
        if (height, width) == (1, 1) {
            return first(spread);
        }
        let last = Place::new(place.row + height - 1, place.col + width - 1);
        let area = Area::between(place, last);
        let is_free = |at: Place| {
            at == place || self.sheet.cell(at).is_empty() && !self.done.contains_key(&at)
        };
        if last.row >= MOST_ROWS || last.col >= MOST_COLUMNS || !area.places().all(is_free) {
            return Value::Fault(Fault::Spill);
        }
        if self.has_read(height * width) {
            return Value::Nothing;
        }
        for at in area.places().filter(|at| *at != place) {
            let value = spread.at(at.row - place.row, at.col - place.col);
            self.done.insert(at, value.clone());
        }
        self.fills.insert(area);
        first(spread)
    }

    /// The formulas in `area`, or that fill a part of it, which are not worked out yet.
    fn unsettled(&self, area: Area, needed: &mut Vec<Place>) {
        if self.settled.contains(&area) {
            return;
        }
        for col in area.cols() {
            let Some(rows) = self.rows.get(col) else {
                break;
            };
            let from = rows.partition_point(|row| *row < area.from.row);
            let to = rows.partition_point(|row| *row <= area.to.row);
            let places = rows[from..to].iter().map(|row| Place::new(*row, col));
            needed.extend(places.filter(|place| !self.done.contains_key(place)));
            self.read.set(self.read.get() + (to - from));
        }
        for filled in self.expected.meeting(area) {
            self.read.set(self.read.get() + 1);
            if !area.holds(filled.from) && !self.done.contains_key(&filled.from) {
                needed.push(filled.from);
            }
        }
    }

    fn column(&self, col: usize) -> Option<&Vec<Value>> {
        let column = self.columns.get(col)?;
        Some(column.get_or_init(|| {
            let habits = *self.habits[col].get_or_init(|| self.sheet.habits(col));
            let cells = self.sheet.rows().map(|row| row.get(col));
            cells
                .map(|cell| match cell {
                    Some(raw) if !is_formula(raw) => Value::of_cell(raw, habits),
                    _ => Value::Nothing,
                })
                .collect()
        }))
    }

    /// What the cell at `place` holds.
    pub(super) fn cell(&self, place: Place) -> &Value {
        self.read.set(self.read.get() + 1);
        if let Some(value) = self.done.get(&place) {
            return value;
        }
        self.column(place.col)
            .and_then(|column| column.get(place.row))
            .unwrap_or(&Value::Nothing)
    }

    /// The cells meant, however many rows there are.
    pub(super) fn meant(&self, cells: &Cells) -> Area {
        match cells {
            Cells::Filled(cell) => {
                let filled = self.fills.from(cell.place);
                filled.unwrap_or(Area::between(cell.place, cell.place))
            }
            _ => cells.area(self.size.0),
        }
    }

    /// The part of `cells` that is in the table.
    pub(super) fn area(&self, cells: &Cells) -> Option<Area> {
        let mut area = self.meant(cells);
        let (rows, cols) = self.size;
        area.to.row = area.to.row.min(rows.checked_sub(1)?);
        area.to.col = area.to.col.min(cols.checked_sub(1)?);
        (area.from.row <= area.to.row && area.from.col <= area.to.col).then_some(area)
    }

    /// What `expr` gives, as one value.
    pub(super) fn value(&self, expr: &Expr) -> Value {
        match expr {
            Expr::Number(value) => Value::number(*value),
            Expr::Text(text) => Value::text(text.as_str()),
            Expr::Bool(value) => Value::Bool(*value),
            Expr::Fault(fault) => Value::Fault(*fault),
            Expr::Value(value) => value.clone(),
            Expr::Nothing => Value::Nothing,
            Expr::Cells(Cells::One(cell)) => self.cell(cell.place).clone(),
            // Many where one value belongs.
            Expr::Cells(cells) => match self.meant(cells) {
                area if area.is_one() => self.cell(area.from).clone(),
                _ => Value::Fault(Fault::Value),
            },
            Expr::Many(_) | Expr::Let(..) | Expr::Apply(..) => self.many(expr).only(),
            Expr::Unknown(..) | Expr::Name(_) => Value::Fault(Fault::Name),
            Expr::Lambda(..) => Value::Fault(Fault::Value),
            Expr::Negate(inner) => negated(&self.value(inner)),
            Expr::Percent(inner) => percent(&self.value(inner)),
            Expr::Operate(operator, a, b) => {
                operate(*operator, &self.value(a), &self.value(b)).into()
            }
            Expr::Call(function, arguments) => {
                let [Expr::Cells(cells)] = arguments.as_slice() else {
                    return function.run(self, arguments).into();
                };
                let area = self.meant(cells);
                // Whole columns have more rows than those in use.
                if area.is_one() || function.name() == "ROWS" {
                    return function.run(self, arguments).into();
                }
                let key = (function.name(), area);
                if let Some(value) = self.known.borrow().get(&key) {
                    return value.clone();
                }
                let value = Value::from(function.run(self, arguments));
                self.known.borrow_mut().insert(key, value.clone());
                value
            }
        }
    }
}

pub(super) fn operate(operator: Operator, a: &Value, b: &Value) -> Result<Value, Fault> {
    let compared = |holds: fn(Ordering) -> bool| {
        for side in [a, b] {
            if let Value::Fault(fault) = side {
                return Err(*fault);
            }
        }
        Ok(Value::Bool(holds(a.compared(b))))
    };
    match operator {
        Operator::Equal => return compared(Ordering::is_eq),
        Operator::NotEqual => return compared(Ordering::is_ne),
        Operator::Less => return compared(Ordering::is_lt),
        Operator::LessOrEqual => return compared(Ordering::is_le),
        Operator::Greater => return compared(Ordering::is_gt),
        Operator::GreaterOrEqual => return compared(Ordering::is_ge),
        Operator::Join => return Ok(Value::text(a.as_text()? + &b.as_text()?)),
        _ => {}
    }
    let (a, b) = (a.as_number()?, b.as_number()?);
    let (x, y) = (a.value, b.value);
    Ok(match operator {
        Operator::Add => Value::like(x + y, a.look.beside(&b.look)),
        Operator::Subtract if a.look.is_date() && b.look.is_date() => Value::number(x - y),
        Operator::Subtract => Value::like(x - y, a.look.beside(&b.look)),
        Operator::Multiply => Value::like(x * y, a.look.times(&b.look)),
        Operator::Divide if y == 0.0 => return Err(Fault::Divide),
        Operator::Divide => Value::like(x / y, a.look.over(&b.look)),
        _ => Value::number(x.powf(y)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: usize = 1_000_000;

    fn now() -> NaiveDateTime {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        day.and_hms_opt(12, 0, 0).unwrap()
    }

    /// What each formula gives beside this table.
    fn check(cases: &[(&str, &str)]) {
        let rows = [
            "Item\tKind\tPrice\tQty\tSold\tShare",
            "Tea\tDrink\t$3.50\t4\t2026-01-15\t25%",
            "Rice\tFood\t$12.00\t10\t2026-02-03\t50%",
            "Phở\tFood\t$1,200.50\t2\t2026-02-20\t12.5%",
            "Milk\tDrink\t$2.25\t\t2026-03-01\t",
        ];
        for (formula, expected) in cases {
            let text = format!("{}\n\t\t\t\t\t\t{formula}\n", rows.join("\n"));
            let sheet = Sheet::read(&text);
            let results = sheet.calculate(now(), LIMIT).unwrap();
            let shown = results.get(Place::new(5, 6)).map(Value::show);
            assert_eq!(shown.as_deref(), Some(*expected), "{formula}");
        }
    }

    #[test]
    fn sums_are_written_like_what_they_sum() {
        check(&[
            ("=SUM(D2:D5)", "16"),
            ("=SUM(C2:C5)", "$1,218.25"),
            ("=SUM(C:C)", "$1,218.25"),
            ("=C2*D2", "$14.00"),
            ("=C2*D2+C3*D3", "$134.00"),
            ("=SUMPRODUCT(C2:C5,D2:D5)", "$2,535.00"),
            ("=AVERAGE(D2:D5)", "5.333333333"),
            ("=C3*F3", "$6.00"),
            ("=D3/D2", "2.5"),
            ("=C3/C2", "3.428571429"),
            ("=F2+F3", "75%"),
            ("=D2*10%", "0.4"),
            ("=MAX(C2:C5)-MIN(C2:C5)", "$1,198.25"),
            ("=E3-E2", "19"),
            ("=E2+30", "2026-02-14"),
            ("=MEDIAN(D2:D5)", "4"),
            ("=MEDIAN(1,2,3,4)", "2.5"),
            ("=ROUND(C4/7, 0)", "$172"),
            ("=ROUND(1.005, 2)", "1.01"),
            ("=ROUNDUP(2.1,0)&\"/\"&ROUNDDOWN(-2.9,0)", "3/-2"),
            ("=-2^2", "4"),
            ("=2^3^2", "64"),
            ("=1+2*3-4/2", "5"),
            ("=0.1+0.2", "0.3"),
            ("=0.1+0.2=0.3", "TRUE"),
            ("=1/0", "#DIV/0!"),
            ("=SQRT(-1)", "#NUM!"),
            ("=A2+1", "#VALUE!"),
            ("=NOPE(1)", "#NAME?"),
        ]);
    }

    #[test]
    fn rows_are_picked_by_what_is_in_them() {
        check(&[
            ("=SUMIF(B2:B5,\"Food\",D2:D5)", "12"),
            ("=SUMIF(B:B,\"food\",C:C)", "$1,212.50"),
            ("=SUMIF(D2:D5,\">3\")", "14"),
            ("=SUMIFS(D2:D5,B2:B5,\"Food\",C2:C5,\">100\")", "2"),
            ("=COUNTIF(A2:A5,\"*i*\")", "2"),
            ("=COUNTIF(A2:A5,\"<>Tea\")", "3"),
            ("=COUNTIF(D2:D5,\"\")", "1"),
            ("=COUNTIF(E2:E5,\">=2026-02-01\")", "3"),
            ("=COUNTIFS(B2:B5,B2)", "2"),
            ("=AVERAGEIF(B2:B5,\"Food\",D2:D5)", "6"),
            ("=AVERAGEIF(B2:B5,\"Toy\",D2:D5)", "#DIV/0!"),
            ("=MAXIFS(C2:C5,B2:B5,\"Drink\")", "$3.50"),
            (
                "=COUNT(A1:F5)&\" \"&COUNTA(A2:D5)&\" \"&COUNTBLANK(D2:D5)",
                "14 15 1",
            ),
            ("=VLOOKUP(\"rice\",A2:D5,3,FALSE)", "$12.00"),
            ("=VLOOKUP(\"Bread\",A2:D5,3,FALSE)", "#N/A"),
            ("=IFERROR(VLOOKUP(\"Bread\",A2:D5,3,0),\"none\")", "none"),
            ("=XLOOKUP(\"Phở\",A2:A5,D2:D5)", "2"),
            ("=XLOOKUP(\"x\",A2:A5,D2:D5,0)", "0"),
            ("=INDEX(A2:A5,MATCH(12,C2:C5,0))", "Rice"),
            ("=MATCH(5,D2:D3)", "1"),
            ("=LARGE(D2:D5,2)&SMALL(D2:D5,1)&RANK(4,D2:D5)", "422"),
        ]);
    }

    #[test]
    fn areas_are_worked_out_cell_by_cell() {
        check(&[
            ("=SUMPRODUCT((B2:B5=\"Food\")*C2:C5)", "$1,212.50"),
            ("=SUM((B2:B5=\"Food\")*(D2:D5>5)*C2:C5)", "$12.00"),
            ("=SUMPRODUCT(--(C2:C5>3),D2:D5)", "16"),
            ("=SUMPRODUCT((MONTH(E2:E5)=2)*D2:D5)", "12"),
            ("=SUMPRODUCT((C2:C5>AVERAGE(C2:C5))*1)", "1"),
            // How many kinds there are.
            ("=SUMPRODUCT(1/COUNTIF(B2:B5,B2:B5))", "2"),
            ("=MAX(IF(B2:B5=\"Drink\",C2:C5))", "$3.50"),
            ("=SUM(D2:D3*C2:D2)", "$105.00"),
            ("=SUM((H:H=\"x\")*1)", "0"),
            ("=SUMPRODUCT((B2:B5=\"Food\")*C2:C4)", "#N/A"),
            ("=SUMPRODUCT(C2:C5,D2:D4)", "#VALUE!"),
        ]);
    }

    #[test]
    fn texts_dates_and_conditions() {
        check(&[
            ("=IF(D2>3,\"many\",\"few\")", "many"),
            ("=IF(D5=0,\"none\")", "none"),
            ("=IF(AND(D2>3,NOT(D3<5)),1,1/0)", "1"),
            ("=IFS(D2>9,\"a\",D2>3,\"b\")", "b"),
            ("=SWITCH(B2,\"Food\",1,\"Drink\",2,3)", "2"),
            ("=A2&\" \"&C2", "Tea $3.50"),
            ("=UPPER(LEFT(A4,2))&LEN(A4)&MID(A3,2,2)&RIGHT(A3)", "PH3ice"),
            ("=TEXTJOIN(\", \",TRUE,A2:A4,D5)", "Tea, Rice, Phở"),
            ("=SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)", "a-b+c"),
            ("=TRIM(\"  a   b \")&PROPER(\"nguyễn an\")", "a bNguyễn An"),
            ("=SEARCH(\"C\",\"abc\")&FIND(\"b\",\"abc\")", "32"),
            (
                "=SEARCH(\"?p*n\",\"map apron\")&SEARCH(\"~?\",\"ab?\")",
                "23",
            ),
            (
                "=TEXT(C4,\"#,##0\")&TEXT(E2,\" dd/mm/yyyy\")",
                "1,201 15/01/2026",
            ),
            ("=TODAY()-E2", "342"),
            ("=TODAY()", "2026-12-23"),
            ("=YEAR(E2)&MONTH(E3)&DAY(E3)&WEEKDAY(E2,2)", "2026234"),
            (
                "=WEEKDAY(E5)&WEEKDAY(E5,2)&WEEKDAY(E5,3)&WEEKDAY(E5,16)",
                "1762",
            ),
            ("=EOMONTH(E2,1)", "2026-02-28"),
            ("=EDATE(\"2026-01-31\",1)", "2026-02-28"),
            ("=DATE(2026,14,1)", "2027-02-01"),
            ("=DATEDIF(E2,E5,\"M\")", "1"),
            (
                "=DATEDIF(\"2024-11-20\",E2,\"y\")&DATEDIF(\"2024-11-20\",E2,\"ym\")\
                 &DATEDIF(\"2024-11-20\",E2,\"md\")&\" \"&DATEDIF(\"2024-11-20\",E2,\"yd\")",
                "1126 56",
            ),
            ("=A2=\"tea\"", "TRUE"),
            ("=D5=0", "TRUE"),
            (
                "=ISBLANK(D5)&ISNUMBER(C2)&ISTEXT(A2)&ISERROR(1/0)",
                "TRUETRUETRUETRUE",
            ),
            ("=G9", ""),
            ("=G9+1", "1"),
            ("=ROUND(PMT(5%/12,12,1000),2)", "-85.61"),
        ]);
    }

    // Failure cases: a function that Excel has says something else here, so a sheet changes its
    // numbers on the way out.
    #[test]
    fn more_functions_count_as_they_do_in_excel() {
        check(&[
            ("=TRUNC(-2.57,1)&MROUND(7,3)&EVEN(3)&ODD(-2)", "-2.564-3"),
            (
                "=GCD(12,18)&\" \"&LCM(4,6)&\" \"&COMBIN(5,2)&\" \"&FACT(5)",
                "6 12 10 120",
            ),
            (
                "=CEILING(-2.5,-2)&FLOOR(-2.5,2)&CEILING.MATH(-2.5)&FLOOR.MATH(-2.5)",
                "-4-4-2-3",
            ),
            ("=ROUND(STDEV(D2:D5),4)", "4.1633"),
            ("=ROUND(VAR.P(D2:D5),4)", "11.5556"),
            ("=QUARTILE(D2:D5,1)&\" \"&PERCENTILE(D2:D5,0.9)", "3 8.8"),
            ("=RANK.AVG(4,D2:D5)&RANK(4,D2:D5,1)", "22"),
            ("=SLOPE({2,4,6},{1,2,3})&INTERCEPT({3,5,7},{1,2,3})", "21"),
            ("=FORECAST(4,{3,5,7},{1,2,3})", "9"),
            ("=MODE(1,2,2,3)&SUMSQ(3,4)", "225"),
            ("=SUBTOTAL(9,D2:D5)&SUBTOTAL(101,D2:D3)", "167"),
            ("=ROUND(FV(5%/12,12,-100),2)", "1227.89"),
            ("=ROUND(PV(8%/12,240,500),2)", "-59777.15"),
            ("=ROUND(NPER(1%,-100,1000),4)", "10.5886"),
            ("=ROUND(RATE(48,-200,8000),6)", "0.77%"),
            ("=ROUND(IRR({-100,30,40,50}),4)", "8.9%"),
            ("=ROUND(NPV(10%,-100,30,40,50),2)", "-1.91"),
            (
                "=ROUND(IPMT(10%/12,1,36,8000),2)&ROUND(PPMT(10%/12,1,36,8000),2)",
                "-66.67-191.47",
            ),
            (
                "=NETWORKDAYS(\"2026-12-01\",\"2026-12-31\",\"2026-12-25\")",
                "22",
            ),
            ("=WORKDAY(\"2026-12-23\",3,\"2026-12-25\")", "2026-12-29"),
            (
                "=WORKDAY(\"2026-12-26\",-1)&\" \"&WORKDAY(\"2026-12-28\",-2,\"2026-12-25\")",
                "2026-12-25 2026-12-23",
            ),
            (
                "=NETWORKDAYS(\"2026-12-27\",\"2026-12-19\",\"2026-12-25\")",
                "-4",
            ),
            (
                "=WEEKNUM(E2)&ISOWEEKNUM(E2)&\" \"&YEARFRAC(E2,\"2026-07-15\")",
                "33 0.5",
            ),
            (
                "=YEARFRAC(\"2026-02-28\",\"2026-08-31\")*360&\" \"&DAYS360(\"2026-02-28\",\"2026-08-31\")",
                "181 180",
            ),
            (
                "=DAYS360(\"2026-01-29\",\"2026-03-31\")&\" \"&DAYS360(\"2026-01-29\",\"2026-03-31\",TRUE)",
                "62 61",
            ),
            (
                "=REPT(\"ab\",2)&CODE(\"A\")&CHAR(66)&REPLACE(\"abcd\",2,2,\"-\")",
                "abab65Ba-d",
            ),
            (
                "=TEXTBEFORE(\"a-b-c\",\"-\",2)&TEXTAFTER(\"a-b-c\",\"-\",-1)",
                "a-bc",
            ),
            ("=TEXTAFTER(\"abc\",\"-\",1,0,0,\"none\")", "none"),
            (
                "=EXACT(\"a\",\"A\")&ISNA(NA())&ISERR(NA())&XOR(TRUE,TRUE)",
                "FALSETRUEFALSEFALSE",
            ),
            (
                "=CHOOSE(2,A2,A3)&LOOKUP(5,D2:D3,A2:A3)&XMATCH(\"r*\",A2:A5,2)",
                "RiceTea2",
            ),
            (
                "=XLOOKUP(5,D2:D4,A2:A4,\"\",-1)&XLOOKUP(5,D2:D4,A2:A4,\"\",1)",
                "TeaRice",
            ),
            ("=ROWS(A2:B5)&COLUMNS(A2:B5)&ROWS(A:A)", "421048576"),
            ("=HYPERLINK(\"https://a.b\",A2)&N(D2)&T(D2)", "Tea4"),
        ]);
    }

    fn results(text: &str) -> Vec<String> {
        let sheet = Sheet::read(text);
        let results = sheet.calculate(now(), LIMIT).unwrap();
        let mut found: Vec<_> = results.iter().collect();
        found.sort_by_key(|(place, _)| *place);
        found.iter().map(|(_, value)| value.show()).collect()
    }

    #[test]
    fn formulas_read_formulas_in_any_order_but_never_themselves() {
        assert_eq!(results("=A2*2\n=A3+1\n4\n"), ["10", "5"]);
        assert_eq!(results("=A1\n"), ["#CIRCLE!"]);
        assert_eq!(results("=A2\n=A1\n=A1+1\n"), ["#CIRCLE!"; 3]);
        assert_eq!(results("1\n=SUM(A:A)\n"), ["#CIRCLE!"]);
        assert_eq!(results("=1/0,=A1+1,=IFERROR(B1;2)\n").len(), 3);
    }

    #[test]
    fn numbers_are_read_the_way_their_column_writes_them() {
        assert_eq!(
            results("Giá;Tổng\n1.200.000 ₫;=SUM(A2:A3)\n350.000 ₫;=A3*2\n"),
            ["1.550.000 ₫", "700.000 ₫"]
        );
        assert_eq!(results("n;x\n1,5;=A2+A3\n2,25;\n"), ["3,75"]);
        assert_eq!(
            results("d,x\n25/12/2026,=A2+7\n3/4/2026,=A3-1\n"),
            ["01/01/2027", "2/4/2026"]
        );
    }

    #[test]
    fn sheet_summary_computes_count_sum_and_average_with_mixed_kind_rules() {
        let sheet = Sheet::read("n,v,d\na,$1.50,2026-01-02\nb,=B2*2,2026-01-03\nc,,\n");
        let results = sheet.calculate(now(), LIMIT).unwrap();
        let summary = |from, to| {
            let block = Area::between(from, to).into();
            let summary = sheet.summary(&block, &results);
            let numbers = summary.numbers.map(|(a, b)| (a.show(), b.show()));
            (summary.count, numbers)
        };
        assert_eq!(
            summary(Place::new(1, 0), Place::new(9, 1)),
            (5, Some(("$4.50".to_owned(), "$2.25".to_owned())))
        );
        assert_eq!(summary(Place::new(1, 2), Place::new(3, 2)), (2, None));

        // Money and a count, together no money.
        let sheet = Sheet::read("$1.50,4\n");
        let whole = Area::between(Place::new(0, 0), Place::new(0, 1)).into();
        let (sum, _) = sheet.summary(&whole, &Results::default()).numbers.unwrap();
        assert_eq!(sum.show(), "5.5");
    }

    #[test]
    fn a_long_chain_is_worked_out_and_a_long_calculation_can_be_put_off() {
        let mut text = "1\n".to_owned();
        for row in 1..20_000 {
            text += &format!("=A{row}+1\n");
        }
        let sheet = Sheet::read(&text);
        let results = sheet.calculate(now(), LIMIT).unwrap();
        let last = results.get(Place::new(19_999, 0)).map(Value::show);
        assert_eq!(last.as_deref(), Some("20000"));
        assert!(sheet.calculate(now(), 100).is_none());
    }
}
