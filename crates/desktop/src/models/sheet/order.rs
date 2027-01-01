//! Puts the rows of a table in order.

use std::cmp::Ordering;
use std::ops::Range;
use std::sync::Arc;

use super::calc::{Results, Value};
use super::formula::{self, Cells, is_formula};
use super::{Place, Sheet};

impl Sheet {
    /// What the cell at `place` holds, or what its formula or one that fills it gives, with how its
    /// column writes numbers.
    pub fn value(&self, place: Place, results: &Results, habits: super::Habits) -> Value {
        let cell = self.cell(place);
        match results.get(place) {
            Some(value) if cell.is_empty() || is_formula(cell) => value.clone(),
            _ => Value::of_cell(cell, habits),
        }
    }

    /// The columns whose cells stay where they are when the rows are sorted: a formula fills them
    /// from row to row, whatever is in the rows.
    pub fn still(&self, results: &Results, header: bool) -> Vec<usize> {
        let body = self.body(header);
        let filled = results.fills().filter(|area| {
            area.height() > 1 && area.from.row < body.end && area.to.row >= body.start
        });
        filled.flat_map(|area| area.cols()).collect()
    }

    /// The rows with one thing each: those under the names and above any that sum them up.
    pub fn body(&self, header: bool) -> Range<usize> {
        let start = usize::from(header).min(self.len());
        let mut end = self.len();
        for (ix, row) in self.rows().enumerate().skip(start).rev() {
            let blank = row.iter().all(String::is_empty);
            if !blank && !row.iter().any(|cell| sums_up(cell, ix)) {
                break;
            }
            end = ix;
        }
        // A table of nothing but such rows has no totals.
        if end == start {
            start..self.len()
        } else {
            start..end
        }
    }

    /// Sorts the body by the column at `col`: numbers and dates by what they are, texts the way a
    /// dictionary has them, and empty cells last either way.
    pub fn sort(&mut self, col: usize, down: bool, header: bool, results: &Results) {
        let body = self.body(header);
        let still = self.still(results, header);
        if still.contains(&col) {
            return;
        }
        let habits = self.habits(col);
        let mut rows: Vec<_> = body
            .clone()
            .map(|row| {
                let value = self.value(Place::new(row, col), results, habits);
                (Key::of(value), row)
            })
            .collect();
        rows.sort_by(|(a, _), (b, _)| a.against(b, down));
        let sorted: Vec<_> = rows
            .into_iter()
            .zip(body.clone())
            .map(|((_, from), to)| {
                let mut row = self.rows[from].clone();
                if from != to && row.cells.iter().any(|cell| is_formula(cell)) {
                    let row = Arc::make_mut(&mut row);
                    row.line = None;
                    for cell in row.cells.iter_mut().filter(|cell| is_formula(cell)) {
                        // A running total goes on reading the row above it.
                        *cell = formula::copied(cell, to as isize - from as isize, 0);
                    }
                }
                for col in &still {
                    let own = self.cell(Place::new(to, *col));
                    if row.cells.get(*col).map_or("", String::as_str) != own {
                        let row = Arc::make_mut(&mut row);
                        row.line = None;
                        if row.cells.len() <= *col {
                            row.cells.resize(self.width, String::new());
                        }
                        row.cells[*col] = own.to_owned();
                    }
                }
                row
            })
            .collect();
        self.rows.splice(body, sorted);
    }
}

/// Whether `cell`, in the row at `row`, is a formula over several rows other than its own.
fn sums_up(cell: &str, row: usize) -> bool {
    is_formula(cell)
        && formula::named_cells(cell)
            .iter()
            .any(|(cells, _)| match cells {
                Cells::One(_) => false,
                // What looks something up names whole columns too, but with a cell of its own row.
                Cells::Columns(..) | Cells::Filled(_) => !names_row(cell, row),
                Cells::Between(a, b) => a.place.row != b.place.row && !names_row(cell, row),
            })
}

/// Whether `formula` names a single cell of the row at `row`.
fn names_row(formula: &str, row: usize) -> bool {
    formula::named_cells(formula)
        .iter()
        .any(|(cells, _)| matches!(cells, Cells::One(cell) if cell.place.row == row))
}

/// A value by which rows are sorted.
pub(super) struct Key {
    value: Value,
    /// A text without its accents, so Đ comes with D and Á with A.
    plain: String,
}

impl Key {
    pub fn of(value: Value) -> Self {
        let plain = match &value {
            Value::Text(text) => without_accents(text.trim()),
            _ => String::new(),
        };
        Self { value, plain }
    }

    pub fn against(&self, other: &Self, down: bool) -> Ordering {
        let last = |key: &Self| matches!(key.value, Value::Nothing | Value::Fault(_));
        last(self).cmp(&last(other)).then_with(|| {
            let order = self
                .plain
                .cmp(&other.plain)
                .then_with(|| self.value.against(&other.value));
            // Texts come after numbers, which have no plain text.
            if down { order.reverse() } else { order }
        })
    }
}

/// `text` in small letters without what stands on or under them.
pub fn without_accents(text: &str) -> String {
    let marks = '\u{300}'..='\u{36f}';
    let letters = text.to_lowercase();
    letters
        .chars()
        .filter(|c| !marks.contains(c))
        .map(plain)
        .collect()
}

fn plain(c: char) -> char {
    const ACCENTED: [(char, &str); 14] = [
        ('a', "àáảãạăằắẳẵặâầấẩẫậäåā"),
        ('c', "çćč"),
        ('d', "đď"),
        ('e', "èéẻẽẹêềếểễệëēěę"),
        ('g', "ğ"),
        ('i', "ìíỉĩịïîī"),
        ('l', "ł"),
        ('n', "ñńň"),
        ('o', "òóỏõọôồốổỗộơờớởỡợöøō"),
        ('r', "ř"),
        ('s', "śšş"),
        ('u', "ùúủũụưừứửữựüûūů"),
        ('y', "ỳýỷỹỵÿ"),
        ('z', "źžż"),
    ];
    if c.is_ascii() {
        return c;
    }
    let found = ACCENTED.iter().find(|(_, letters)| letters.contains(c));
    found.map_or(c, |(plain, _)| *plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(text: &str, col: usize, down: bool) -> String {
        let mut sheet = Sheet::read(text);
        let results = sheet.calculate(Default::default(), 10_000).unwrap();
        sheet.sort(col, down, sheet.has_header(), &results);
        sheet.write().replace('\n', " ")
    }

    #[test]
    fn numbers_and_dates_go_by_what_they_are_and_blanks_last() {
        assert_eq!(
            sorted("n\n10\n9\n\n\"$1,000\"\n2", 0, false),
            "n 2 9 10 \"$1,000\" "
        );
        assert_eq!(sorted("n\n10\n9\n\n2\n", 0, true), "n 10 9 2  ");
        assert_eq!(
            sorted("d\n2/3/2026\n15/1/2026\n1/12/2025\n", 0, false),
            "d 1/12/2025 15/1/2026 2/3/2026 "
        );
        assert_eq!(sorted("n\nb\n3\na\n", 0, false), "n 3 a b ");
    }

    #[test]
    fn sort_orders_accented_text_diacritic_insensitively() {
        assert_eq!(
            sorted("t\nhuế\nĐà Nẵng\nẤn\nem\nan\nDao\n", 0, false),
            "t an Ấn Đà Nẵng Dao em huế "
        );
    }

    #[test]
    fn a_total_stays_below_and_a_formula_goes_with_its_row() {
        let text = "n,v,x\na,3,=B2*2\nb,1,=B3*$B$2\nc,2,=B4+B3\n,,\nall,=SUM(B2:B4),\n";
        assert_eq!(
            sorted(text, 1, false),
            "n,v,x b,1,=B2*$B$2 c,2,=B3+B2 a,3,=B4*2 ,, all,=SUM(B2:B4), "
        );
    }

    // Failure cases: sorting takes a formula that fills the rows below it somewhere else, or puts
    // its cells there as if they were typed.
    #[test]
    fn what_a_formula_fills_down_stays_where_it_is() {
        let text = "n,v,s\na,3,=SORT(B2:B4)\nb,1,\nc,2,\n";
        assert_eq!(sorted(text, 1, false), "n,v,s b,1,=SORT(B2:B4) c,2, a,3, ");
        assert_eq!(sorted(text, 2, true), text.replace('\n', " "));
    }

    #[test]
    fn rows_that_look_things_up_are_no_totals() {
        let sheet = Sheet::read("n,v\nb,\"=VLOOKUP(A2,D:E,2,0)\"\na,\"=SUMIF(D2:D9,A3,E2:E9)\"\n");
        assert_eq!(sheet.body(true), 1..3);
        assert_eq!(Sheet::read("n,v\nall,=SUM(B:B)\n").body(true), 1..2);
    }
}
