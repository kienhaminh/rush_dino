//! Tables: a CSV file read into cells, changed, and written back so that whatever was not touched
//! stays as it was. A cell that starts with `=` is a formula, as in every spreadsheet that opens
//! or saves one.

mod calc;
mod edit;
pub mod formula;
mod functions;
pub mod given;
pub mod number;
mod order;
pub mod place;
mod spread;

use std::sync::Arc;

pub use calc::{Results, Summary, Value};
pub use edit::{Copied, Pasted};
use formula::is_formula;
use number::Habits;
pub use order::without_accents;
pub use place::{Area, Block, Place};

/// What may stand between the cells of a file. The comma comes last, as it is also in texts and
/// numbers.
const SEPARATORS: [char; 4] = ['\t', ';', '|', ','];

/// How many cells formulas may read before they are given up.
pub const READ_AT_MOST: usize = 1_000_000_000;

/// How many rows are looked at to tell how a file is written.
const SAMPLE: usize = 50;

/// A table. A copy of it costs little, as rows that stay the same are shared.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    rows: Vec<Arc<Row>>,
    width: usize,
    /// How wide the file is. Columns past it came by typing and go again once they are empty.
    own_width: usize,
    style: Style,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Row {
    cells: Vec<String>,
    /// The line of the file this is, until one of its cells changes.
    line: Option<Box<str>>,
}

/// How a file is written.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Style {
    separator: char,
    line_end: &'static str,
    /// The last line has an end too.
    ends: bool,
    /// Every cell stands in quotes.
    quoted: bool,
    /// It starts with the mark Excel wants to see before it reads anything but English.
    marked: bool,
}

const MARK: char = '\u{feff}';

impl Sheet {
    /// Reads the text of a CSV file, whatever stands between its cells.
    pub fn read(text: &str) -> Self {
        let body = text.strip_prefix(MARK).unwrap_or(text);
        Self::read_by(body, separator_of(body), body.len() < text.len())
    }

    fn read_by(body: &str, separator: char, marked: bool) -> Self {
        let mut line_end = None;
        let mut ends = body.is_empty();
        let mut quoted = !body.is_empty();
        let mut rows = Vec::new();
        for line in Lines::of(body, separator) {
            line_end = line_end.or(line.end);
            ends = line.end.is_some();
            quoted &= line.quoted;
            rows.push(Arc::new(Row {
                cells: line.cells,
                line: Some(line.text.into()),
            }));
        }
        let width = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
        Self {
            rows,
            width,
            own_width: width,
            style: Style {
                separator,
                line_end: line_end.unwrap_or("\n"),
                ends,
                quoted,
                marked,
            },
        }
    }

    /// The text of the file.
    pub fn write(&self) -> String {
        self.write_with(|_, cell| cell.into())
    }

    /// The text of the file with what its formulas give in place of them, for whoever only reads
    /// the numbers.
    pub fn write_calculated(&self, results: &Results) -> String {
        self.write_with(|place, cell| match results.get(place) {
            Some(value) => value.show().into(),
            None => cell.into(),
        })
    }

    fn write_with<'a>(
        &'a self,
        shown: impl Fn(Place, &'a str) -> std::borrow::Cow<'a, str>,
    ) -> String {
        let mut out = String::new();
        if self.style.marked {
            out.push(MARK);
        }
        for (ix, row) in self.rows.iter().enumerate() {
            if ix > 0 {
                out.push_str(self.style.line_end);
            }
            let cells = row.cells.iter().enumerate();
            let shown = |col, cell: &'a String| shown(Place::new(ix, col), cell);
            if let Some(line) = &row.line
                && cells.clone().all(|(col, cell)| shown(col, cell) == *cell)
            {
                out.push_str(line);
                continue;
            }
            for (col, cell) in cells {
                if col > 0 {
                    out.push(self.style.separator);
                }
                let quoted = self.style.quoted;
                write_cell(&mut out, &shown(col, cell), self.style.separator, quoted);
            }
        }
        if self.style.ends && !self.is_empty() {
            out.push_str(self.style.line_end);
        }
        out
    }

    pub fn rows(&self) -> impl ExactSizeIterator<Item = &[String]> + DoubleEndedIterator {
        self.rows.iter().map(|row| row.cells.as_slice())
    }

    /// How many rows there are.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// How many columns there are.
    pub fn width(&self) -> usize {
        self.width
    }

    /// What was typed into the cell at `place`.
    pub fn cell(&self, place: Place) -> &str {
        self.rows
            .get(place.row)
            .and_then(|row| row.cells.get(place.col))
            .map_or("", String::as_str)
    }

    /// The whole table, if it has a cell.
    pub fn area(&self) -> Option<Area> {
        let last = Place::new(self.len().checked_sub(1)?, self.width.checked_sub(1)?);
        Some(Area::between(Place::default(), last))
    }

    /// The part of `area` that is in the table.
    pub fn within(&self, area: Area) -> Option<Area> {
        let last = self.area()?.to;
        let to = Place::new(area.to.row.min(last.row), area.to.col.min(last.col));
        (area.from.row <= to.row && area.from.col <= to.col).then_some(Area { to, ..area })
    }

    /// Whether the first row names the columns: it has only texts, and under one of them stands
    /// something else. Years count as names there.
    pub fn has_header(&self) -> bool {
        let habits: Vec<_> = (0..self.width).map(|col| self.habits(col)).collect();
        self.has_header_by(&habits)
    }

    /// The same for who knows how each column writes its numbers.
    pub fn has_header_by(&self, habits: &[Habits]) -> bool {
        let Some(first) = self.rows.first() else {
            return false;
        };
        let mut texts = 0;
        let mut told = false;
        for (col, name) in first.cells.iter().enumerate() {
            if is_formula(name) {
                return false;
            }
            let habits = habits.get(col).copied().unwrap_or_default();
            match Value::of_cell(name, habits) {
                Value::Nothing => continue,
                Value::Text(_) => texts += 1,
                Value::Number(number) if is_year(number.value, name) => {}
                _ => return false,
            }
            let below = self.rows[1..].iter().filter_map(|row| row.cells.get(col));
            told |= below
                .take(SAMPLE)
                .any(|cell| is_formula(cell) || !is_text(&Value::of_cell(cell, habits)));
        }
        // A table of texts alone: its first row is as good as any other, but far more often than
        // not it is names.
        texts > 0 && (told || self.len() > 1)
    }

    /// The first cell from the top, row by row, that is not the same in `other`, and the last one.
    /// `None` when they are the same.
    pub fn changed(&self, other: &Self) -> Option<Area> {
        let mut found: Option<Area> = None;
        for row in 0..self.len().max(other.len()) {
            if let (Some(a), Some(b)) = (self.rows.get(row), other.rows.get(row))
                && (Arc::ptr_eq(a, b) || a.cells == b.cells)
            {
                continue;
            }
            for col in 0..self.width.max(other.width) {
                let place = Place::new(row, col);
                if self.cell(place) != other.cell(place) {
                    found = Some(match found {
                        Some(area) => area.with(place),
                        None => Area::between(place, place),
                    });
                }
            }
        }
        found
    }
}

fn is_text(value: &Value) -> bool {
    matches!(value, Value::Text(_) | Value::Nothing)
}

fn is_year(value: f64, name: &str) -> bool {
    (1900.0..=2100.0).contains(&value) && name.trim().len() == 4
}

/// Writes `cell` between `separator`s, in quotes where it must be or `quoted` says so.
fn write_cell(out: &mut String, cell: &str, separator: char, quoted: bool) {
    let special = |c: char| c == separator || matches!(c, '"' | '\n' | '\r');
    if quoted || cell.contains(special) {
        out.push('"');
        out.push_str(&cell.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(cell);
    }
}

/// What stands between the cells of a file: what gives the most rows as wide as the first one.
fn separator_of(body: &str) -> char {
    let rate = |separator: &char| {
        let lines: Vec<_> = Lines::of(body, *separator).take(SAMPLE).collect();
        let first = lines.first().map_or(0, |line| line.cells.len());
        if first < 2 {
            return (0, 0);
        }
        let alike = |line: &&Line| line.cells.len() == first && !line.torn;
        let count = lines.iter().filter(alike).count();
        // One row alone can only tell by how many cells it has.
        (count, if lines.len() == 1 { first } else { 0 })
    };
    let best = SEPARATORS
        .iter()
        .rev()
        .max_by_key(|separator| rate(separator));
    match best {
        Some(separator) if rate(separator).0 > 0 => *separator,
        _ => ',',
    }
}

/// A line of a file, which goes on over any line end within quotes.
struct Line<'a> {
    text: &'a str,
    cells: Vec<String>,
    /// All of its cells stand in quotes.
    quoted: bool,
    /// A cell starts with a quote that does not end it, as when it was cut at the wrong places.
    torn: bool,
    end: Option<&'static str>,
}

struct Lines<'a> {
    rest: &'a str,
    separator: char,
}

impl<'a> Lines<'a> {
    fn of(body: &'a str, separator: char) -> Self {
        Self {
            rest: body,
            separator,
        }
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = Line<'a>;

    fn next(&mut self) -> Option<Line<'a>> {
        if self.rest.is_empty() {
            return None;
        }
        let text = self.rest;
        let mut line = Line {
            text,
            cells: Vec::new(),
            quoted: true,
            torn: false,
            end: None,
        };
        let mut at = 0;
        loop {
            let (cell, len) = quoted_cell(&text[at..], self.separator).unwrap_or_else(|| {
                line.quoted = false;
                line.torn |= text[at..].starts_with('"');
                let ends = |c: char| c == self.separator || matches!(c, '\n' | '\r');
                let len = text[at..].find(ends).unwrap_or(text.len() - at);
                (text[at..at + len].to_owned(), len)
            });
            line.cells.push(cell);
            at += len;
            if !text[at..].starts_with(self.separator) {
                break;
            }
            at += self.separator.len_utf8();
        }
        line.text = &text[..at];
        line.end = ["\r\n", "\n", "\r"]
            .into_iter()
            .find(|end| text[at..].starts_with(end));
        self.rest = &text[at + line.end.map_or(0, str::len)..];
        Some(line)
    }
}

/// The cell in quotes `rest` starts with, and how long it is with them. `None` for one without,
/// also when its quotes only stand around its first words.
fn quoted_cell(rest: &str, separator: char) -> Option<(String, usize)> {
    let inner = rest.strip_prefix('"')?;
    let mut from = 0;
    loop {
        let at = from + inner[from..].find('"')?;
        let after = &inner[at + 1..];
        if after.starts_with('"') {
            from = at + 2;
        } else if after.is_empty() || after.starts_with([separator, '\n', '\r']) {
            return Some((inner[..at].replace("\"\"", "\""), at + 2));
        } else {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(text: &str) -> Vec<Vec<String>> {
        Sheet::read(text).rows().map(<[_]>::to_vec).collect()
    }

    #[test]
    fn a_file_is_written_back_as_it_was() {
        for text in [
            "",
            "a",
            "a,b\n1,2\n",
            "a,b\r\n1,2\r\n",
            "a,b\n1,2",
            "\u{feff}a;b\n\"1\";2\n",
            "a,b\n\n1\n,,,\n\n",
            "a,\"b \"\"c\"\"\",\"d\ne\"\n1,2,3\n",
            "\"open,1\n2,3\n",
            "\"a\" b,c\n",
            "a\tb\n1\t\"2\"\n",
        ] {
            assert_eq!(Sheet::read(text).write(), text, "{text:?}");
        }
    }

    #[test]
    fn cells_are_read_out_of_their_quotes() {
        assert_eq!(
            cells("a,\"b \"\"c\"\"\",\"d\ne\"\n,2,\n"),
            [["a", "b \"c\"", "d\ne"], ["", "2", ""]]
        );
        // Quotes that never close, or close too early, are part of the text.
        assert_eq!(cells("\"open,1\n2,3"), [["\"open", "1"], ["2", "3"]]);
        assert_eq!(cells("\"a\" b,c"), [["\"a\" b", "c"]]);
        assert_eq!(cells("a\n\nb\n"), [["a"], [""], ["b"]]);
        assert_eq!(cells(""), Vec::<Vec<String>>::new());
    }

    #[test]
    fn what_stands_between_cells_is_told_by_the_rows() {
        for (text, separator) in [
            ("a,b,c\n1,2,3", ','),
            ("a;b\n1,5;2,5\n3,5;4,5", ';'),
            ("1,5;2,5\n3,5;4,5", ';'),
            ("a\tb\n1, 2\t3, 4", '\t'),
            ("a|b\n1|2", '|'),
            ("name,note\nx,one; two\ny,z", ','),
            ("one line; of text, that is it, yes", ','),
            ("alone", ','),
            ("\"a;b\",c\n\"d;e\",f", ','),
        ] {
            assert_eq!(separator_of(text), separator, "{text:?}");
        }
    }

    #[test]
    fn the_first_row_is_names_when_it_differs_from_what_is_below() {
        for (text, header) in [
            ("Name,Price\nTea,3", true),
            ("Tea,3\nCoffee,4", false),
            ("City,2024,2025\nHue,3,4", true),
            ("Name,City\nAn,Hue", true),
            ("Name,City", false),
            ("2024,2025\n1,2", false),
            ("Name,Total\nTea,=1+2", true),
            (",Jan,Feb\nTea,1,2", true),
            ("", false),
        ] {
            assert_eq!(Sheet::read(text).has_header(), header, "{text:?}");
        }
    }

    #[test]
    fn what_changed_is_told_by_its_corners() {
        let old = Sheet::read("a,b,c\n1,2,3\n4,5,6");
        let changed = |text| old.changed(&Sheet::read(text)).map(|area| area.name());
        assert_eq!(changed("a,b,c\n1,2,3\n4,5,6\n"), None);
        assert_eq!(changed("a,b,c\n1,9,3\n4,5,9"), Some("B2:C3".to_owned()));
        assert_eq!(
            changed("a,b,c\n1,2,3\n4,5,6\n7,8,9"),
            Some("A4:C4".to_owned())
        );
        assert_eq!(changed("a,b,c\n1,2,3"), Some("A3:C3".to_owned()));
    }
}
