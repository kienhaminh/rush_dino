//! Many values at once: `SUMPRODUCT((B2:B9="Food")*C2:C9)` works one out for each cell, and
//! `SORT(B2:C9)` gives as many as it finds.

use std::sync::Arc;

use super::calc::{Value, Work, operate};
use super::formula::{Cells, Expr, Fault};
use super::functions::Run;
use super::number::{Kind, Look};
use super::place::{Area, Place};

/// The most values one part of a formula may give.
pub(super) const MOST_VALUES: usize = 1 << 20;

/// Values in rows and columns, row by row. There is always one.
#[derive(Debug, Clone, PartialEq)]
pub struct Spread {
    pub size: (usize, usize),
    pub values: Vec<Value>,
    /// They are cells of the table. An empty one of those does not count, any other does.
    pub in_table: bool,
}

/// What stands where one side has nothing to put beside the other.
static MISSING: Value = Value::Fault(Fault::Missing);

impl Spread {
    pub fn one(value: Value) -> Self {
        Self {
            size: (1, 1),
            values: vec![value],
            in_table: false,
        }
    }

    /// Rows and columns by what stands in each place.
    pub fn of(
        size: (usize, usize),
        mut value: impl FnMut(usize, usize) -> Value,
    ) -> Result<Self, Fault> {
        if size.0 == 0 || size.1 == 0 {
            return Err(Fault::Empty);
        }
        if size.0.saturating_mul(size.1) > MOST_VALUES {
            return Err(Fault::Spill);
        }
        let places = (0..size.0).flat_map(|row| (0..size.1).map(move |col| (row, col)));
        Ok(Self {
            size,
            values: places.map(|(row, col)| value(row, col)).collect(),
            in_table: false,
        })
    }

    pub fn is_one(&self) -> bool {
        self.size == (1, 1)
    }

    pub fn get(&self, row: usize, col: usize) -> Option<&Value> {
        let within = row < self.size.0 && col < self.size.1;
        self.values.get(row * self.size.1 + col).filter(|_| within)
    }

    /// The same as part of `grid`.
    pub(super) fn part_of(self, grid: &Grid) -> Self {
        let in_table = match grid {
            Grid::Cells(_) => true,
            Grid::Given(spread) => spread.in_table,
        };
        Self { in_table, ..self }
    }

    /// The value for a place in something larger: one row or one column goes with every other.
    pub fn at(&self, row: usize, col: usize) -> &Value {
        let along = |at: usize, size: usize| if size == 1 { 0 } else { at };
        self.get(along(row, self.size.0), along(col, self.size.1))
            .unwrap_or(&MISSING)
    }

    /// The value where one belongs.
    pub fn only(mut self) -> Value {
        match self.values.pop() {
            Some(value) if self.values.is_empty() => value,
            _ => Value::Fault(Fault::Value),
        }
    }

    fn map(self, change: impl Fn(&Value) -> Value) -> Self {
        Self {
            size: self.size,
            values: self.values.iter().map(change).collect(),
            in_table: false,
        }
    }

    /// How many rows and columns there are up to the last one with something in it.
    pub fn used(&self) -> (usize, usize) {
        let mut used = (1, 1);
        for (row, values) in self.values.chunks(self.size.1).enumerate() {
            if let Some(col) = values.iter().rposition(|value| *value != Value::Nothing) {
                used = (row + 1, used.1.max(col + 1));
            }
        }
        used
    }
}

impl From<Result<Self, Fault>> for Spread {
    fn from(result: Result<Self, Fault>) -> Self {
        result.unwrap_or_else(|fault| Self::one(Value::Fault(fault)))
    }
}

/// The size of what values of these sizes give when they are put beside each other.
fn largest(sizes: impl Iterator<Item = (usize, usize)>) -> (usize, usize) {
    sizes.fold((1, 1), |all, size| (all.0.max(size.0), all.1.max(size.1)))
}

/// Cells a function goes through: some of the table, or what a part of the formula gave.
pub(super) enum Grid {
    Cells(Area),
    Given(Arc<Spread>),
}

impl Grid {
    pub fn size(&self) -> (usize, usize) {
        match self {
            Self::Cells(area) => (area.height(), area.width()),
            Self::Given(spread) => spread.size,
        }
    }

    /// The value at a place, which must lie within.
    pub fn at<'a>(&'a self, work: &'a Work, row: usize, col: usize) -> &'a Value {
        match self {
            Self::Cells(area) => work.cell(Place::new(area.from.row + row, area.from.col + col)),
            Self::Given(spread) => spread.at(row, col),
        }
    }

    /// Row by row.
    pub fn values<'a>(&'a self, work: &'a Work) -> impl Iterator<Item = &'a Value> {
        let (height, width) = self.size();
        (0..height).flat_map(move |row| (0..width).map(move |col| self.at(work, row, col)))
    }
}

impl Work<'_> {
    /// All that `expr` gives.
    pub(super) fn many(&self, expr: &Expr) -> Spread {
        if !expr.is_many() {
            return Spread::one(self.value(expr));
        }
        match expr {
            Expr::Cells(cells) => {
                let area = self.part(cells);
                Spread::of((area.height(), area.width()), |row, col| {
                    self.cell(Place::new(area.from.row + row, area.from.col + col))
                        .clone()
                })
                .map(|spread| spread.part_of(&Grid::Cells(area)))
                .into()
            }
            Expr::Many(given) => given.as_ref().clone(),
            Expr::Negate(inner) => self.many(inner).map(negated),
            Expr::Percent(inner) => self.many(inner).map(percent),
            Expr::Operate(operator, a, b) => {
                let (a, b) = (self.many(a), self.many(b));
                let size = largest([a.size, b.size].into_iter());
                Spread::of(size, |row, col| {
                    operate(*operator, a.at(row, col), b.at(row, col)).into()
                })
                .into()
            }
            Expr::Call(function, arguments) => match function.how() {
                Run::Many(run) => run(self, arguments).into(),
                Run::One(run) => {
                    let whole = |ix: usize| function.takes_cells(ix);
                    self.for_each(arguments, whole, |all| run(self, all).into())
                        .into()
                }
            },
            Expr::Let(names, result) => {
                let mut known = Vec::with_capacity(names.len());
                for (name, value) in names {
                    let value = self.kept(value.with(&known));
                    known.push((name.clone(), value));
                }
                self.many(&result.with(&known))
            }
            Expr::Apply(to, arguments) => self.applied(to, arguments.to_vec()),
            _ => Spread::one(self.value(expr)),
        }
    }

    /// `expr` worked out, unless it is what a function wants to see as it is: cells, or another
    /// function.
    fn kept(&self, expr: Expr) -> Expr {
        match expr {
            Expr::Cells(_) | Expr::Lambda(..) => expr,
            many if many.is_many() => Expr::Many(Arc::new(self.many(&many))),
            one => Expr::Value(self.value(&one)),
        }
    }

    /// What the `LAMBDA` in `to` gives for `arguments`.
    pub(super) fn applied(&self, to: &Expr, arguments: Vec<Expr>) -> Spread {
        let Expr::Lambda(names, body) = to else {
            return Spread::one(Value::Fault(Fault::Value));
        };
        // Each time takes as long as looking at some cells.
        if names.len() != arguments.len() || self.has_read(10) {
            return Spread::one(Value::Fault(Fault::Value));
        }
        let given = arguments.into_iter().map(|argument| self.kept(argument));
        let given: Vec<_> = names.iter().cloned().zip(given).collect();
        self.many(&body.with(&given))
    }

    /// Works something out for each value of its arguments, but for those it takes as a whole.
    fn for_each(
        &self,
        arguments: &[Expr],
        whole: impl Fn(usize) -> bool,
        run: impl Fn(&[Expr]) -> Value,
    ) -> Result<Spread, Fault> {
        let mut now = Vec::with_capacity(arguments.len());
        let mut many = Vec::new();
        for (ix, argument) in arguments.iter().enumerate() {
            // Worked out once, however often it is used.
            now.push(if whole(ix) {
                self.kept(argument.clone())
            } else {
                let spread = self.many(argument);
                if spread.is_one() {
                    Expr::Value(spread.only())
                } else {
                    many.push((ix, spread));
                    Expr::Nothing
                }
            });
        }
        if many.is_empty() {
            return Ok(Spread::one(run(&now)));
        }
        let size = largest(many.iter().map(|(_, spread)| spread.size));
        Spread::of(size, |row, col| {
            for (ix, spread) in &many {
                now[*ix] = Expr::Value(spread.at(row, col).clone());
            }
            run(&now)
        })
    }

    /// The cells meant, also past the end of the table unless they are far too many.
    fn part(&self, cells: &Cells) -> Area {
        let area = self.meant(cells);
        if area.height().saturating_mul(area.width()) <= MOST_VALUES {
            return area;
        }
        self.area(cells)
            .unwrap_or(Area::between(area.from, area.from))
    }

    /// The argument at `ix` as cells to go through.
    pub(super) fn grid(&self, arguments: &[Expr], ix: usize) -> Result<Grid, Fault> {
        Ok(match arguments.get(ix).ok_or(Fault::Missing)? {
            Expr::Cells(cells) => Grid::Cells(self.part(cells)),
            Expr::Fault(fault) => return Err(*fault),
            Expr::Many(spread) => Grid::Given(spread.clone()),
            other => Grid::Given(Arc::new(self.many(other))),
        })
    }
}

pub(super) fn negated(value: &Value) -> Value {
    let number = value.as_number();
    number
        .map(|number| Value::like(-number.value, number.look))
        .into()
}

pub(super) fn percent(value: &Value) -> Value {
    let look = Look {
        kind: Kind::Percent,
        ..Look::default()
    };
    let number = value.as_number();
    number
        .map(|number| Value::like(number.value / 100.0, look))
        .into()
}

#[cfg(test)]
mod tests {
    use super::super::{Results, Sheet};
    use super::*;

    const SHOP: &str = "\
Item,Kind,Qty,
Tea,Drink,4,
Rice,Food,10,
Phở,Food,2,
tea,Drink,,
";

    fn results(text: &str) -> (Sheet, Results) {
        let sheet = Sheet::read(text);
        let results = sheet.calculate(Default::default(), 1_000_000).unwrap();
        (sheet, results)
    }

    /// What `formula` fills beside the shop, a `/` between the rows.
    fn filled(formula: &str) -> String {
        let quoted = format!("\"{}\"", formula.replace('"', "\"\""));
        let (_, results) =
            results(&SHOP.replacen("Kind,Qty,\n", &format!("Kind,Qty,{quoted}\n"), 1));
        let place = Place::new(0, 3);
        let area = results.filled(place).unwrap_or(Area::between(place, place));
        let shown = |row: usize| {
            let cells = area
                .cols()
                .map(|col| results.get(Place::new(row, col)).unwrap().show());
            cells.collect::<Vec<_>>().join(" ")
        };
        area.rows().map(shown).collect::<Vec<_>>().join("/")
    }

    #[test]
    fn a_formula_fills_as_many_cells_as_it_finds() {
        for (formula, expected) in [
            ("=FILTER(A2:C5,B2:B5=\"Food\")", "Rice Food 10/Phở Food 2"),
            ("=FILTER(A2:A5,C2:C5>3)", "Tea/Rice"),
            ("=FILTER(A2:A5,C2:C5>99)", "#CALC!"),
            ("=FILTER(A2:A5,C2:C5>99,\"none\")", "none"),
            ("=FILTER(A2:C5,{1,0,1})", "Tea 4/Rice 10/Phở 2/tea "),
            (
                "=SORT(A2:C5,3,-1)",
                "Rice Food 10/Tea Drink 4/Phở Food 2/tea Drink ",
            ),
            (
                "=SORT(A2:C5,{2,3})",
                "Tea Drink 4/tea Drink /Phở Food 2/Rice Food 10",
            ),
            ("=SORTBY(A2:A5,B2:B5,-1,C2:C5)", "Phở/Rice/Tea/tea"),
            ("=UNIQUE(A2:A5)", "Tea/Rice/Phở"),
            ("=UNIQUE(A2:A5,,TRUE)", "Rice/Phở"),
            ("=UNIQUE(A2:B5)", "Tea Drink/Rice Food/Phở Food"),
            ("=SEQUENCE(2,3,5,-1)", "5 4 3/2 1 0"),
            (
                "=SEQUENCE(3,,DATE(2026,12,30))",
                "2026-12-30/2026-12-31/2027-01-01",
            ),
            ("=TRANSPOSE(A2:B3)", "Tea Rice/Drink Food"),
            ("=TAKE(A2:C5,-2,1)", "Phở/tea"),
            ("=DROP(A2:C5,2,-1)", "Phở Food/tea Drink"),
            ("=TAKE(A2:C5,1)", "Tea Drink 4"),
            ("=CHOOSECOLS(A2:C3,3,-3)", "4 Tea/10 Rice"),
            ("=CHOOSEROWS(A2:B5,-1,1)", "tea Drink/Tea Drink"),
            ("=VSTACK(A2:B2,A4)", "Tea Drink/Phở #N/A"),
            ("=HSTACK(A2:A3,C2:C3)", "Tea 4/Rice 10"),
            ("=TOCOL(A2:B3,,TRUE)", "Tea/Rice/Drink/Food"),
            ("=TOROW(C2:C5,1)", "4 10 2"),
            ("=WRAPROWS(SEQUENCE(5),2,\"\")", "1 2/3 4/5 "),
            ("=WRAPCOLS({1,2,3},2,0)", "1 3/2 0"),
            ("=EXPAND({1,2},2,3,0)", "1 2 0/0 0 0"),
            ("=TEXTSPLIT(\"a,b;c\",\",\",\";\",,,\"-\")", "a b/c -"),
            ("=TEXTSPLIT(\"a, b\",{\",\",\" \"},,TRUE)", "a b"),
            ("=INDEX(A2:C5,2,)", "Rice Food 10"),
            ("=INDEX(A2:C5,0,1)", "Tea/Rice/Phở/tea"),
            ("=XLOOKUP(\"rice\",A2:A5,B2:C5)", "Food 10"),
            ("=XLOOKUP({\"Phở\";\"x\"},A2:A5,C2:C5,\"?\")", "2/?"),
            ("=ROW(A2:A4)", "2/3/4"),
            ("=MMULT({1,2;3,4},{1;1})", "3/7"),
            ("=FREQUENCY(C2:C5,{3,5})", "1/1/1"),
            ("=B2:B4=\"Food\"", "FALSE/TRUE/TRUE"),
            ("=C2:C4*{1,10}", "4 40/10 100/2 20"),
            ("=UPPER(A2:A3)&\"!\"", "TEA!/RICE!"),
            ("=IF(C2:C5>3,A2:A5,\"\")", "Tea/Rice//"),
            ("=VLOOKUP({\"Tea\";\"Phở\"},A2:C5,3,0)", "4/2"),
        ] {
            assert_eq!(filled(formula), expected, "{formula}");
        }
    }

    #[test]
    fn many_values_go_into_other_functions() {
        for (formula, expected) in [
            ("=SUM(FILTER(C2:C5,B2:B5=\"Food\"))", "12"),
            ("=COUNTA(UNIQUE(B2:B5))", "2"),
            // Of the cells only those with something in them count, of anything else all.
            ("=COUNTA(TAKE(C2:C5,-2),INDEX(A2:C5,4,0))", "3"),
            ("=COUNTA(LET(all,C2:C5,all))", "3"),
            ("=COUNTA(UNIQUE(C2:C5))&COUNTA(SORT(C2:C5))", "44"),
            (
                "=TEXTJOIN(\", \",TRUE,SORT(UNIQUE(A2:A5)))",
                "Phở, Rice, Tea",
            ),
            ("=SUM(LARGE(C2:C5,{1,2}))", "14"),
            ("=INDEX(SORT(C2:C5),2)", "4"),
            ("=ROWS(FILTER(A2:A5,C2:C5>3))", "2"),
            ("=SUMIF(FILTER(A2:A5,C2:C5>3),\"Tea\")", "#VALUE!"),
            ("=LET(n,C2:C4,SUM(n)/COUNT(n))", "5.333333333"),
            ("=LET(x,2,y,x*3,x+y)", "8"),
            ("=REDUCE(0,C2:C4,LAMBDA(sum,n,sum+n^2))", "120"),
            ("=LAMBDA(a,b,a*b)(3,4)", "12"),
        ] {
            assert_eq!(filled(formula), expected, "{formula}");
        }
        for (formula, expected) in [
            ("=MAP(C2:C4,LAMBDA(n,n*2))", "8/20/4"),
            ("=SCAN(0,C2:C4,LAMBDA(sum,n,sum+n))", "4/14/16"),
            ("=BYROW(B2:C4,LAMBDA(row,COUNTA(row)))", "2/2/2"),
            ("=BYCOL(B2:C5,LAMBDA(col,COUNTA(col)))", "4 3"),
            ("=MAKEARRAY(2,2,LAMBDA(r,c,r*10+c))", "11 12/21 22"),
        ] {
            assert_eq!(filled(formula), expected, "{formula}");
        }
    }

    /// What stands in a table with these cells, a `|` between them.
    fn shown(cells: &str) -> String {
        let mut sheet = Sheet::read("");
        for (row, line) in cells.split('/').enumerate() {
            for (col, cell) in line.split('|').enumerate() {
                sheet.set(Place::new(row, col), cell);
            }
        }
        let results = sheet.calculate(Default::default(), 1_000_000).unwrap();
        let shown = sheet.write_calculated(&results).replace(',', "|");
        shown.trim_end().replace('\n', "/")
    }

    // Failure cases: a formula writes over what someone typed, one that reads what another fills
    // sees empty cells, or two of them go round for ever.
    #[test]
    fn formulas_fill_free_cells_only_and_others_read_them() {
        for (cells, expected) in [
            ("3|=SORT(A1:A3)/1|x/2|", "3|#SPILL!/1|x/2|"),
            // Past the end of the table, too.
            ("=SEQUENCE(2,2)", "1|2/3|4"),
            ("=SUM(B1#)|=SEQUENCE(3)", "6|1/|2/|3"),
            ("=SUM(B:B)|=SEQUENCE(3)", "6|1/|2/|3"),
            (
                "=C2*2|=SEQUENCE(COUNTA(C1:C9))|=SEQUENCE(3)",
                "4|1|1/|2|2/|3|3",
            ),
            ("=A2+1/=SEQUENCE(1,2)", "2|/1|2"),
            ("=SEQUENCE(COUNTA(A1:A9)+1)", "#CIRCLE!"),
            ("=B2|=SEQUENCE(A1+2)", "|#CIRCLE!"),
            // The upper one is there first.
            ("=SEQUENCE(1,3)/|=SEQUENCE(1)", "1|2|3/|1|"),
            ("|=SEQUENCE(3)/=SEQUENCE(1,3)", "|1/#SPILL!|2/|3"),
            ("=NOSUCH(1)|=A1+1|=IFERROR(A1,0)", "#NAME?|#NAME?|#NAME?"),
        ] {
            assert_eq!(shown(cells), expected, "{cells}");
        }
    }
}
