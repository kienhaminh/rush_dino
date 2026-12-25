//! Changes to a table.

use std::ops::RangeInclusive;
use std::sync::Arc;

use super::formula::{self, Moved, is_formula};
use super::place::{Block, Place};
use super::{Lines, Results, Row, Sheet, write_cell};

/// Cells taken along, to put them somewhere else in this app.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Copied {
    /// As they were typed, row by row.
    pub cells: Vec<Vec<String>>,
    /// The rows they were in and the first column: formulas move along with them. `None` once they
    /// are gone from there, when their formulas go on naming the cells they named.
    pub from: Option<(Vec<usize>, usize)>,
}

/// What is put into a table.
#[derive(Debug, Clone, PartialEq)]
pub enum Pasted {
    Cells(Copied),
    /// Rows by line, cells by tab, as every spreadsheet copies them.
    Text(String),
}

impl Sheet {
    /// Types `text` into the cell at `place`, which may lie past the end.
    pub fn set(&mut self, place: Place, text: &str) {
        self.set_all([(place, text.to_owned())]);
    }

    /// Types into many cells at once.
    pub fn set_all(&mut self, cells: impl IntoIterator<Item = (Place, String)>) {
        self.type_in(cells);
        self.trim();
    }

    pub(super) fn type_in(&mut self, cells: impl IntoIterator<Item = (Place, String)>) {
        for (place, text) in cells {
            if self.cell(place) == text {
                continue;
            }
            if place.col >= self.width {
                self.widen(place.col + 1);
            }
            if place.row >= self.rows.len() {
                let blank = Row {
                    cells: vec![String::new(); self.width],
                    line: None,
                };
                self.rows.resize(place.row + 1, Arc::new(blank));
            }
            let row = Arc::make_mut(&mut self.rows[place.row]);
            row.line = None;
            if row.cells.len() < self.width {
                row.cells.resize(self.width, String::new());
            }
            row.cells[place.col] = text;
        }
    }

    /// Empties cells. Those past the end are empty anyway.
    pub fn clear(&mut self, block: &Block) {
        self.set_all(block.places().map(|place| (place, String::new())));
    }

    /// Makes the table `width` columns wide. Rows that were shorter than the others stay so.
    fn widen(&mut self, width: usize) {
        for row in &mut self.rows {
            if row.cells.len() == self.width {
                let row = Arc::make_mut(row);
                row.line = None;
                row.cells.resize(width, String::new());
            }
        }
        self.width = width;
    }

    /// Lets go of empty rows and columns at the end, except those the file came with.
    fn trim(&mut self) {
        let blank = |row: &Row| row.cells.iter().all(String::is_empty);
        while let Some(row) = self.rows.last()
            && row.line.is_none()
            && blank(row)
        {
            self.rows.pop();
        }
        let used = self
            .rows
            .iter()
            .filter_map(|row| row.cells.iter().rposition(|cell| !cell.is_empty()))
            .max()
            .map_or(0, |last| last + 1)
            .max(self.own_width);
        if used < self.width {
            for row in &mut self.rows {
                if row.cells.len() > used {
                    let row = Arc::make_mut(row);
                    row.line = None;
                    row.cells.truncate(used);
                }
            }
            self.width = used;
        }
    }

    /// Puts `count` empty rows in before the one at `at`.
    pub fn insert_rows(&mut self, at: usize, count: usize) {
        if at >= self.rows.len() {
            return;
        }
        let blank = Arc::new(Row {
            cells: vec![String::new(); self.width],
            line: None,
        });
        self.rows.splice(at..at, std::iter::repeat_n(blank, count));
        self.follow(Moved::RowsIn { at, count });
    }

    pub fn remove_rows(&mut self, rows: RangeInclusive<usize>) {
        let Some(count) = self.rows.len().checked_sub(*rows.start()) else {
            return;
        };
        let (at, count) = (*rows.start(), count.min(rows.count()));
        self.rows.drain(at..at + count);
        self.follow(Moved::RowsOut { at, count });
    }

    /// Puts `count` empty columns in before the one at `at`.
    pub fn insert_cols(&mut self, at: usize, count: usize) {
        if at >= self.width {
            return;
        }
        for row in &mut self.rows {
            if row.cells.len() > at {
                let row = Arc::make_mut(row);
                row.line = None;
                row.cells
                    .splice(at..at, std::iter::repeat_n(String::new(), count));
            }
        }
        self.width += count;
        self.own_width += count;
        self.follow(Moved::ColsIn { at, count });
    }

    pub fn remove_cols(&mut self, cols: RangeInclusive<usize>) {
        let Some(count) = self.width.checked_sub(*cols.start()) else {
            return;
        };
        let (at, count) = (*cols.start(), count.min(cols.count()));
        for row in &mut self.rows {
            let end = row.cells.len().min(at + count);
            if end > at {
                let row = Arc::make_mut(row);
                row.line = None;
                row.cells.drain(at..end);
            }
        }
        self.width -= count;
        self.own_width = self.own_width.min(self.width);
        if self.width == 0 {
            self.rows.clear();
        }
        self.follow(Moved::ColsOut { at, count });
    }

    /// Keeps every formula on the cells it names.
    fn follow(&mut self, moved: Moved) {
        for (row_ix, row) in self.rows.iter_mut().enumerate() {
            for col in 0..row.cells.len() {
                let cell = &row.cells[col];
                if !is_formula(cell) {
                    continue;
                }
                // Where the formula was before.
                let place = match moved {
                    Moved::RowsIn { at, count } if row_ix >= at => {
                        Place::new(row_ix.saturating_sub(count).max(at), col)
                    }
                    Moved::ColsIn { at, count } if col >= at => {
                        Place::new(row_ix, col.saturating_sub(count).max(at))
                    }
                    _ => Place::new(row_ix, col),
                };
                if let Some(new) = formula::after(cell, place, moved) {
                    let row = Arc::make_mut(row);
                    row.line = None;
                    row.cells[col] = new;
                }
            }
        }
    }

    // ---- Copies ----

    /// The cells of `block` for elsewhere in this app; `cut` when they go from here. What a formula
    /// fills comes along as it is, unless the formula does, which fills cells there again.
    pub fn copied(&self, block: &Block, results: &Results, cut: bool) -> Copied {
        let cell = |place: Place| match (results.filled(place), results.get(place)) {
            (Some(filled), Some(value)) if !block.holds(filled.from) => value.show(),
            _ => self.cell(place).to_owned(),
        };
        let cells = |row: &usize| {
            let places = block.cols.clone().map(|col| Place::new(*row, col));
            places.map(cell).collect()
        };
        Copied {
            cells: block.rows.iter().map(cells).collect(),
            from: (!cut).then(|| (block.rows.clone(), *block.cols.start())),
        }
    }

    /// The cells of `block` for other apps, with what formulas give.
    pub fn copied_text(&self, block: &Block, results: &Results) -> String {
        let shown = |place| match results.get(place) {
            Some(value) => value.show(),
            None => self.cell(place).to_owned(),
        };
        if block.is_one() {
            return shown(Place::new(block.rows[0], *block.cols.start()));
        }
        let mut out = String::new();
        for (ix, row) in block.rows.iter().enumerate() {
            if ix > 0 {
                out.push('\n');
            }
            for col in block.cols.clone() {
                if col > *block.cols.start() {
                    out.push('\t');
                }
                write_cell(&mut out, &shown(Place::new(*row, col)), '\t', false);
            }
        }
        out
    }

    /// Puts `pasted` in from the first cell of `over` on, over and over where it fits into it more
    /// than once. Rows past those of `over` go where `row` says, counted from its first one.
    /// Returns where it stands now.
    pub fn paste(
        &mut self,
        pasted: &Pasted,
        over: &Block,
        row: impl Fn(usize) -> usize,
    ) -> Option<Block> {
        let copied = match pasted {
            Pasted::Cells(copied) => copied.clone(),
            Pasted::Text(text) => Copied {
                cells: Lines::of(text, '\t').map(|line| line.cells).collect(),
                from: None,
            },
        };
        let height = copied.cells.len();
        let width = copied.cells.iter().map(Vec::len).max()?;
        if width == 0 {
            return None;
        }
        // Only whole copies go into a larger block.
        let times = |room: usize, one: usize| if room.is_multiple_of(one) { room } else { one };
        let left = *over.cols.start();
        let block = Block {
            rows: (0..times(over.rows.len(), height))
                .map(|ix| over.rows.get(ix).copied().unwrap_or_else(|| row(ix)))
                .collect(),
            cols: left..=left + times(over.cols.clone().count(), width) - 1,
        };
        let mut cells = Vec::new();
        for (ix, row) in block.rows.iter().enumerate() {
            for col in block.cols.clone() {
                let (line, at) = (ix % height, (col - left) % width);
                let cell = copied.cells[line].get(at).map_or("", String::as_str);
                let text = match &copied.from {
                    Some((rows, first)) if is_formula(cell) => formula::copied(
                        cell,
                        *row as isize - rows[line] as isize,
                        col as isize - (first + at) as isize,
                    ),
                    _ => cell.to_owned(),
                };
                cells.push((Place::new(*row, col), text));
            }
        }
        self.set_all(cells);
        Some(block)
    }

    /// Repeats the first row of `block` down it, or its first column across.
    pub fn fill(&mut self, block: &Block, results: &Results, across: bool) {
        let mut first = block.clone();
        if across {
            first.cols = *block.cols.start()..=*block.cols.start();
        } else {
            first.rows.truncate(1);
        }
        let copied = self.copied(&first, results, false);
        self.paste(&Pasted::Cells(copied), block, |ix| ix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> Block {
        formula::named_cells(&format!("={name}"))[0]
            .0
            .area(100)
            .into()
    }

    /// `text` after `change`.
    fn after(text: &str, change: impl FnOnce(&mut Sheet)) -> String {
        let mut sheet = Sheet::read(text);
        change(&mut sheet);
        sheet.write()
    }

    #[test]
    fn only_the_rows_that_change_are_written_anew() {
        let text = "a,\"b\"\r\n\"1\",2\r\n3,\"4\"\r\n";
        let out = after(text, |sheet| sheet.set(Place::new(1, 1), "x, y"));
        assert_eq!(out, "a,\"b\"\r\n1,\"x, y\"\r\n3,\"4\"\r\n");
        let quoted = after("\"a\",\"b\"\n\"1\",\"2\"\n", |sheet| {
            sheet.set(Place::new(1, 1), "3");
        });
        assert_eq!(quoted, "\"a\",\"b\"\n\"1\",\"3\"\n");
    }

    #[test]
    fn typing_past_the_end_makes_room_and_clearing_gives_it_back() {
        let text = "a,b\n1,2\n";
        let mut sheet = Sheet::read(text);
        sheet.set(Place::new(3, 3), "x");
        assert_eq!(sheet.write(), "a,b,,\n1,2,,\n,,,\n,,,x\n");
        sheet.set(Place::new(3, 3), "");
        assert_eq!(sheet.write(), text);
        assert_eq!(after("", |sheet| sheet.set(Place::new(0, 0), "a")), "a\n");
        // An empty row the file came with stays.
        assert_eq!(after("a\n\n", |sheet| sheet.clear(&block("A1:C9"))), "\n\n");
    }

    #[test]
    fn rows_and_columns_come_and_go_with_the_formulas_that_name_them() {
        let text = "n,v\na,1\nb,2\nall,=SUM(B2:B3)\n";
        assert_eq!(
            after(text, |sheet| sheet.insert_rows(3, 1)),
            "n,v\na,1\nb,2\n,\nall,=SUM(B2:B4)\n"
        );
        assert_eq!(
            after(text, |sheet| sheet.remove_rows(1..=1)),
            "n,v\nb,2\nall,=SUM(B2:B2)\n"
        );
        assert_eq!(
            after(text, |sheet| sheet.insert_cols(1, 1)),
            "n,,v\na,,1\nb,,2\nall,,=SUM(C2:C3)\n"
        );
        assert_eq!(
            after(text, |sheet| sheet.remove_cols(0..=0)),
            "v\n1\n2\n=SUM(A2:A3)\n"
        );
        assert_eq!(after(text, |sheet| sheet.remove_cols(0..=5)), "");
        assert_eq!(after(text, |sheet| sheet.remove_rows(9..=9)), text);
    }

    #[test]
    fn a_copied_formula_moves_along_and_a_cut_one_does_not() {
        let text = "1,=A1*2\n2,\n3,\n";
        let copy = |cut| {
            after(text, |sheet| {
                let copied = Pasted::Cells(sheet.copied(&block("B1"), &Results::default(), cut));
                let over = block("B2:B3");
                assert_eq!(sheet.paste(&copied, &over, |ix| ix), Some(over));
            })
        };
        assert_eq!(copy(false), "1,=A1*2\n2,=A2*2\n3,=A3*2\n");
        assert_eq!(copy(true), "1,=A1*2\n2,=A1*2\n3,=A1*2\n");
        assert_eq!(
            after(text, |sheet| sheet.fill(
                &block("B1:B3"),
                &Results::default(),
                false
            )),
            copy(false)
        );
    }

    // Failure cases: a copy of filled cells comes out empty, or a formula copied along with them
    // is blocked by its own results.
    #[test]
    fn what_a_formula_fills_is_copied_as_it_is_unless_the_formula_comes_along() {
        let sheet = Sheet::read("3,=SORT(A1:A3)\n1,\n2,\n");
        let results = sheet.calculate(Default::default(), 1_000).unwrap();
        let copy = |name| sheet.copied(&block(name), &results, false).cells;
        assert_eq!(copy("B2:B4"), [["2"], ["3"], [""]]);
        assert_eq!(copy("B1:B2"), [["=SORT(A1:A3)"], [""]]);
        assert_eq!(sheet.copied_text(&block("B1:B3"), &results), "1\n2\n3");
        assert_eq!(sheet.write_calculated(&results), "3,1\n1,2\n2,3\n");
    }

    #[test]
    fn text_from_other_apps_goes_into_its_cells() {
        let paste = |text: &str, over| {
            after("a,b\n", |sheet| {
                let over = block(over);
                let first = over.rows[0];
                sheet.paste(&Pasted::Text(text.to_owned()), &over, |ix| first + ix);
            })
        };
        assert_eq!(paste("1\t2\n3\t4\n", "A2"), "a,b\n1,2\n3,4\n");
        assert_eq!(paste("1,5", "B2"), "a,b\n,\"1,5\"\n");
        assert_eq!(paste("x", "A2:B3"), "a,b\nx,x\nx,x\n");
        assert_eq!(paste("1\n2", "A2:A4"), "a,b\n1,\n2,\n");
        assert_eq!(paste("\"a\nb\"\tc", "A2"), "a,b\n\"a\nb\",c\n");
    }

    #[test]
    fn rows_in_between_that_are_hidden_stay_as_they_are() {
        let shown = Block {
            rows: vec![0, 2],
            cols: 0..=1,
        };
        let text = "1,=A1\n2,b\n3,=A3\n4,d\n";
        assert_eq!(after(text, |sheet| sheet.clear(&shown)), ",\n2,b\n,\n4,d\n");
        assert_eq!(
            after(text, |sheet| sheet.fill(&shown, &Results::default(), false)),
            "1,=A1\n2,b\n1,=A3\n4,d\n"
        );
        let copied = Sheet::read(text).copied(&shown, &Results::default(), false);
        let pasted = after(text, |sheet| {
            let over = block("D1");
            sheet.paste(&Pasted::Cells(copied), &over, |ix| ix * 3);
        });
        assert_eq!(pasted, "1,=A1,,1,=D1\n2,b,,,\n3,=A3,,,\n4,d,,3,=D4\n");
    }

    #[test]
    fn a_copy_for_other_apps_has_what_formulas_give() {
        let sheet = Sheet::read("a,b\n1,=A2*2\n");
        let now = chrono::NaiveDateTime::default();
        let results = sheet.calculate(now, 100).unwrap();
        assert_eq!(sheet.copied_text(&block("A1:B2"), &results), "a\tb\n1\t2");
        assert_eq!(sheet.copied_text(&block("B2"), &results), "2");
        assert_eq!(sheet.write_calculated(&results), "a,b\n1,2\n");
    }
}
