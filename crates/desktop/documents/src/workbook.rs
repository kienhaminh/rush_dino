//! A workbook as text: each sheet as a grid with the names of its columns and the numbers of its
//! rows, what its formulas give in the cells, and the formulas themselves under it. A sheet is
//! read cell by cell, since one can hold millions.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    io::{BufRead, Read, Seek},
};

use quick_xml::{
    Reader,
    escape::resolve_xml_entity,
    events::{BytesStart, Event},
};
use roxmltree::Node;

use crate::{
    INVALID, Problem, Written, drawing,
    package::{Links, Package, child, children, is_on, tree, value},
};

mod change;
mod entry;
mod formula;
mod formulas;
mod functions;
mod grid;
mod looks;
mod plan;
mod results;
mod shift;
mod styles;
mod tables;

pub use change::{Changed, set_cells};
pub use functions::{arguments_of, mark};
use looks::Look;
pub(crate) use looks::plain_number;
pub use results::Given;

/// Formulas written under a sheet; the rest are counted.
const MAX_FORMULAS: usize = 200;
/// The most kept of the texts cells share; a cell past it reads as empty.
const MAX_SHARED: usize = 128 * 1024 * 1024;

pub(crate) fn read<R: Read + Seek>(
    package: &mut Package<R>,
    out: &mut Written,
) -> Result<(), Problem> {
    let main = package.main("xl/workbook.xml")?;
    let text = package.optional(&main)?;
    let links = package.links(&main)?;
    let part = |kind: &str| {
        let link = links.values().find(|link| link.kind == kind);
        link.map_or_else(|| format!("xl/{kind}.xml"), |link| link.target.clone())
    };
    let strings = package
        .stream(&part("sharedStrings"), |part| shared(part))?
        .unwrap_or_default();
    let looks = looks::of_styles(&package.optional(&part("styles"))?);

    let book = tree(&text);
    let root = book.as_ref().map(|book| book.root_element());
    // Workbooks from old Macs count days from 1904.
    let from_1904 = root
        .and_then(|root| value(child(root, "workbookPr")?, "date1904"))
        .is_some_and(|flag| is_on(Some(flag)));
    let sheets = sheets(package, root, &links)?;
    let count = sheets.len();
    for (at, sheet) in sheets.iter().enumerate() {
        if out.is_full() {
            break;
        }
        let hidden = if sheet.hidden { ", hidden" } else { "" };
        out.line(&format!(
            "--- Sheet \"{}\" ({} of {count}{hidden}) ---",
            sheet.name,
            at + 1
        ));
        let room = out.room();
        let grid = package.stream(&sheet.part, |part| {
            Grid::read(part, &strings, &looks, from_1904, room)
        });
        match grid {
            Ok(Some(grid)) => grid.write(out),
            // Such as a sheet that is one chart.
            Ok(None) => {}
            Err(problem) if problem == INVALID => {
                out.line("[This sheet is damaged and cannot be read]");
            }
            Err(problem) => return Err(problem),
        }
        beside(&sheet.part, package, out)?;
        out.gap();
    }
    Ok(())
}

/// A sheet as the workbook lists it.
struct Sheet {
    name: String,
    part: String,
    hidden: bool,
}

/// The sheets in their order; without a list, by their numbers.
fn sheets<R: Read + Seek>(
    package: &Package<R>,
    book: Option<Node>,
    links: &Links,
) -> Result<Vec<Sheet>, Problem> {
    let listed = book.and_then(|book| child(book, "sheets")).map(|sheets| {
        let sheets = children(sheets, "sheet").filter_map(|sheet| {
            let link = links.get(value(sheet, "id")?)?;
            Some(Sheet {
                name: value(sheet, "name")?.to_owned(),
                part: link.target.clone(),
                hidden: matches!(value(sheet, "state"), Some(state) if state != "visible"),
            })
        });
        sheets.collect::<Vec<_>>()
    });
    if let Some(listed) = listed.filter(|sheets| !sheets.is_empty()) {
        return Ok(listed);
    }
    let parts = package.names("xl/worksheets/sheet").into_iter();
    let sheets: Vec<_> = parts
        .enumerate()
        .map(|(at, part)| Sheet {
            name: format!("Sheet{}", at + 1),
            part,
            hidden: false,
        })
        .collect();
    if sheets.is_empty() {
        return Err(INVALID);
    }
    Ok(sheets)
}

/// The charts on a sheet by their names, and what people noted at its cells.
fn beside<R: Read + Seek>(
    sheet: &str,
    package: &mut Package<R>,
    out: &mut Written,
) -> Result<(), Problem> {
    let links = package.links(sheet)?;
    let of_kind = |kind: &str| {
        let of_kind = links.values().filter(|link| link.kind == kind);
        of_kind.map(|link| link.target.clone()).collect::<Vec<_>>()
    };
    for part in of_kind("drawing") {
        let mut charts: Vec<_> = package.links(&part)?.into_values().collect();
        charts.retain(|link| link.kind == "chart");
        charts.sort_by(|a, b| a.target.cmp(&b.target));
        for chart in charts {
            let text = package.optional(&chart.target)?;
            if let Some(tree) = tree(&text) {
                out.line(&drawing::chart_name(tree.root_element()));
            }
        }
    }
    // A newer conversation also leaves a note that says to update Excel.
    let talks = of_kind("threadedComment");
    let notes = if talks.is_empty() {
        of_kind("comments")
    } else {
        talks
    };
    for part in notes {
        let text = package.optional(&part)?;
        let Some(tree) = tree(&text) else { continue };
        for note in tree.descendants() {
            if !matches!(note.tag_name().name(), "comment" | "threadedComment") {
                continue;
            }
            let said: String = note
                .descendants()
                .filter(|part| matches!(part.tag_name().name(), "t" | "text"))
                .filter_map(|part| part.text())
                .collect();
            let cell = value(note, "ref").unwrap_or("?");
            if !said.trim().is_empty() {
                out.line(&format!("[Comment at {cell}] {}", in_line(&said)));
            }
        }
    }
    Ok(())
}

/// The cells of a sheet that have something in them.
#[derive(Default)]
struct Grid {
    cells: Vec<(u32, u32, String)>,
    formulas: Vec<formulas::Formula>,
}

/// The cell being read.
#[derive(Default)]
struct Cell {
    row: u32,
    column: u32,
    kind: String,
    look: usize,
    value: String,
    formula: String,
    /// The cells a formula was filled into, when the file writes it once for all.
    area: Option<String>,
    /// Its formula is written at another cell.
    filled: bool,
}

impl Grid {
    /// Reads cells until their text passes `room`, more than which nobody will see.
    fn read(
        part: &mut dyn BufRead,
        strings: &Shared,
        looks: &[Look],
        from_1904: bool,
        room: usize,
    ) -> Result<Self, Problem> {
        let mut grid = Self::default();
        let mut size = 0;
        let mut cell = Cell::default();
        let (mut row, mut column) = (0, 0);
        let mut inside = "";
        each(part, |event| {
            match event {
                Part::Start(name, tag) => match name {
                    "row" => {
                        row = attribute(tag, "r")
                            .and_then(|r| r.parse().ok())
                            .unwrap_or(row + 1);
                        column = 0;
                    }
                    "c" => {
                        let at = attribute(tag, "r").and_then(|r| formulas::place(&r));
                        (row, column) = at.unwrap_or((row, column + 1));
                        cell = Cell {
                            row,
                            column,
                            kind: attribute(tag, "t").unwrap_or_default(),
                            look: attribute(tag, "s")
                                .and_then(|s| s.parse().ok())
                                .unwrap_or(0),
                            ..Default::default()
                        };
                    }
                    "v" | "t" => inside = "value",
                    // How a Japanese word is said, beside the word.
                    "rPh" => inside = "aside",
                    "f" => {
                        inside = "formula";
                        cell.area = attribute(tag, "ref");
                        cell.filled = attribute(tag, "t").as_deref() == Some("shared");
                    }
                    _ => {}
                },
                Part::Text(text) => match inside {
                    "value" => cell.value.push_str(text),
                    "formula" => cell.formula.push_str(text),
                    _ => {}
                },
                Part::End("c") => {
                    let cell = std::mem::take(&mut cell);
                    let text = shown(&cell, strings, looks, from_1904);
                    let in_cell = cell.value.is_empty() && !text.is_empty();
                    if !cell.formula.is_empty() && (cell.area.is_some() || !in_cell) {
                        size += cell.formula.len();
                        grid.formulas.push(formulas::Formula {
                            row: cell.row,
                            column: cell.column,
                            area: cell.area.filter(|area| area.contains(':')),
                            text: plain(&cell.formula),
                        });
                    }
                    if !text.is_empty() {
                        size += text.len() + 1;
                        grid.cells.push((cell.row, cell.column, text));
                    }
                }
                Part::End("v" | "t" | "f" | "rPh") => inside = "",
                Part::End("sheetData") => return false,
                Part::End(_) => {}
            }
            size <= room
        })?;
        Ok(grid)
    }

    fn write(mut self, out: &mut Written) {
        if self.cells.is_empty() {
            out.line("[Empty]");
            return;
        }
        self.cells.sort_by_key(|(row, column, _)| (*row, *column));
        let columns: BTreeSet<u32> = self.cells.iter().map(|(_, column, _)| *column).collect();
        let head: Vec<_> = columns.iter().map(|at| formulas::letters(*at)).collect();
        out.line(&format!("\t{}", head.join("\t")));
        let at: HashMap<u32, usize> = columns.iter().copied().zip(0..).collect();
        for row in self.cells.chunk_by(|a, b| a.0 == b.0) {
            if out.is_full() {
                return;
            }
            let mut line = row[0].0.to_string();
            let mut reached = None;
            for (_, column, text) in row {
                let to = at[column];
                let tabs = to + 1 - reached.map_or(0, |reached: usize| reached + 1);
                line.extend(std::iter::repeat_n('\t', tabs));
                line.push_str(text);
                reached = Some(to);
            }
            out.line(&line);
        }
        let groups = formulas::groups(self.formulas);
        if !groups.is_empty() {
            out.line("[Formulas]");
        }
        for (cells, formula) in groups.iter().take(MAX_FORMULAS) {
            out.line(&format!("{cells} ={formula}"));
        }
        if let Some(more) = groups.len().checked_sub(MAX_FORMULAS + 1) {
            out.line(&format!("[{} more formulas]", more + 1));
        }
    }
}

/// What a cell shows.
fn shown(cell: &Cell, strings: &Shared, looks: &[Look], from_1904: bool) -> String {
    let value = cell.value.as_str();
    if value.is_empty() {
        // Written by a program that left the counting to Excel.
        return match cell.formula.as_str() {
            _ if cell.kind == "str" => String::new(),
            "" => String::new(),
            formula => format!("={}", plain(formula)),
        };
    }
    match cell.kind.as_str() {
        "s" => {
            let text = value
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|at| strings.get(at));
            in_line(text.unwrap_or_default())
        }
        "b" if value.trim() == "1" => "TRUE".into(),
        "b" => "FALSE".into(),
        "" | "n" => looks
            .get(cell.look)
            .copied()
            .unwrap_or_default()
            .shown(value.trim(), from_1904),
        _ => in_line(value),
    }
}

/// A formula as people type it. Newer functions have a mark in the file.
fn plain(formula: &str) -> String {
    let marks = ["_xlfn.", "_xlws.", "_xlpm."];
    let plain = marks
        .iter()
        .fold(formula.to_owned(), |text, mark| text.replace(mark, ""));
    in_line(&plain)
}

/// A text on one line and in one cell of the grid.
fn in_line(text: &str) -> String {
    let text = without_escapes(text);
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines.collect::<Vec<_>>().join(" / ").replace('\t', " ")
}

/// The file writes a letter XML cannot hold, such as a line's old end, as `_x000D_`.
fn without_escapes(text: &str) -> Cow<'_, str> {
    if !text.contains("_x") {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        let code = rest
            .get(at + 2..at + 6)
            .filter(|_| rest.as_bytes().get(at + 6) == Some(&b'_'));
        let letter = code
            .and_then(|code| u32::from_str_radix(code, 16).ok())
            .and_then(char::from_u32);
        let (kept, next) = match letter {
            Some(_) => (at, at + 7),
            None => (at + 2, at + 2),
        };
        out.push_str(&rest[..kept]);
        out.extend(letter);
        rest = &rest[next..];
    }
    out.push_str(rest);
    out.into()
}

/// The texts cells refer to by number.
fn shared(part: &mut dyn BufRead) -> Result<Shared, Problem> {
    let mut all = Shared::default();
    let (mut inside, mut aside) = (false, false);
    each(part, |event| {
        match event {
            Part::Start("t", _) => inside = !aside,
            Part::Start("rPh", _) => aside = true,
            Part::Text(more) if inside => all.text.push_str(more),
            Part::End("t") => inside = false,
            Part::End("rPh") => aside = false,
            Part::End("si") => all.ends.push(all.text.len()),
            _ => {}
        }
        all.text.len() + all.ends.len() * 8 <= MAX_SHARED
    })?;
    Ok(all)
}

/// The shared texts one after the other: a workbook can have millions, most of them short.
#[derive(Default)]
struct Shared {
    text: String,
    ends: Vec<usize>,
}

impl Shared {
    fn get(&self, at: usize) -> Option<&str> {
        let begin = at
            .checked_sub(1)
            .map_or(Some(0), |at| self.ends.get(at).copied())?;
        self.text.get(begin..*self.ends.get(at)?)
    }
}

enum Part<'a> {
    Start(&'a str, &'a BytesStart<'a>),
    Text(&'a str),
    End(&'a str),
}

/// Hands on the tags, by their names without a prefix, and the text between them, until `with`
/// has enough.
fn each(part: &mut dyn BufRead, mut with: impl FnMut(Part) -> bool) -> Result<(), Problem> {
    let mut reader = Reader::from_reader(part);
    let mut held = Vec::new();
    loop {
        held.clear();
        let event = reader.read_event_into(&mut held).map_err(|_| INVALID)?;
        let go_on = match event {
            Event::Start(tag) => with(Part::Start(tag.local_name().as_ref(), &tag)),
            Event::Empty(tag) => {
                let name = tag.local_name();
                with(Part::Start(name.as_ref(), &tag)) && with(Part::End(name.as_ref()))
            }
            Event::End(tag) => with(Part::End(tag.local_name().as_ref())),
            Event::Text(text) => with(Part::Text(&text)),
            Event::CData(text) => with(Part::Text(&text)),
            Event::GeneralRef(name) => {
                let mut letter = String::new();
                if let Ok(Some(code)) = name.resolve_char_ref() {
                    letter.push(code);
                } else if let Some(known) = resolve_xml_entity(&name) {
                    letter.push_str(known);
                }
                with(Part::Text(&letter))
            }
            Event::Eof => return Ok(()),
            _ => true,
        };
        if !go_on {
            return Ok(());
        }
    }
}

fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    let mut attributes = tag.attributes().flatten();
    let found = attributes.find(|attribute| attribute.key.as_ref() == name)?;
    Some(found.value.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_of;

    // Failure cases: an empty cell moves the ones after it to the left, a date reads as 46380,
    // a sheet comes under another's name, and a formula hides what it gives.
    #[test]
    fn xlsx_read_extracts_sheets_dates_formulas_comments_and_hidden_state() {
        let sheet = "<x:worksheet xmlns:x=\"x\"><x:sheetData>\
            <x:row r=\"1\"><x:c r=\"A1\" t=\"s\"><x:v>0</x:v></x:c><x:c r=\"D1\" t=\"s\"><x:v>1</x:v></x:c></x:row>\
            <x:row r=\"3\"><x:c r=\"B3\" s=\"1\"><x:v>46380</x:v></x:c><x:c r=\"D3\"><x:f>A1*2</x:f><x:v>0.30000000000000004</x:v></x:c></x:row>\
            <x:row r=\"4\"><x:c r=\"A4\" t=\"b\"><x:v>1</x:v></x:c><x:c r=\"D4\"><x:f>A2*2</x:f><x:v>4</x:v></x:c></x:row>\
            <x:row r=\"5\"><x:c r=\"A5\" t=\"e\"><x:v>#DIV/0!</x:v></x:c><x:c r=\"D5\"><x:f>_xlfn.CONCAT(A1,\"&lt;\")</x:f></x:c></x:row>\
            </x:sheetData></x:worksheet>";
        let found = text_of(&[
            (
                "xl/workbook.xml",
                "<workbook xmlns:r=\"r\"><sheets><sheet name=\"Chi phí\" sheetId=\"7\" r:id=\"r2\"/><sheet name=\"Ẩn\" sheetId=\"1\" state=\"hidden\" r:id=\"r1\"/></sheets></workbook>",
            ),
            (
                "xl/_rels/workbook.xml.rels",
                "<Relationships><Relationship Id=\"r1\" Type=\"http://x/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"r2\" Type=\"http://x/worksheet\" Target=\"/xl/worksheets/sheet2.xml\"/></Relationships>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><sheetData/></worksheet>",
            ),
            ("xl/worksheets/sheet2.xml", sheet),
            (
                "xl/worksheets/_rels/sheet2.xml.rels",
                "<Relationships><Relationship Id=\"r1\" Type=\"http://x/comments\" Target=\"../comments1.xml\"/></Relationships>",
            ),
            (
                "xl/comments1.xml",
                "<comments><commentList><comment ref=\"D3\"><text><r><t>Xem </t></r><r><t>lại</t></r></text></comment></commentList></comments>",
            ),
            (
                "xl/sharedStrings.xml",
                "<sst><si><t>Khoản &amp; mục</t></si><si><r><t>Hai</t></r><r><t>\ndòng</t></r><rPh><t>aside</t></rPh></si></sst>",
            ),
            (
                "xl/styles.xml",
                "<styleSheet><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"14\"/></cellXfs></styleSheet>",
            ),
        ]);
        assert_eq!(
            found,
            "--- Sheet \"Chi phí\" (1 of 2) ---\n\tA\tB\tD\n\
             1\tKhoản & mục\t\tHai / dòng\n\
             3\t\t2026-12-24\t0.3\n\
             4\tTRUE\t\t4\n\
             5\t#DIV/0!\t\t=CONCAT(A1,\"<\")\n\
             [Formulas]\nD3:D4 =A1*2\n\
             [Comment at D3] Xem lại\n\n\
             --- Sheet \"Ẩn\" (2 of 2, hidden) ---\n[Empty]"
        );
    }

    #[test]
    fn without_escapes_decodes_excel_hex_escapes() {
        assert_eq!(without_escapes("a_x000D_b_x005F_x000D_"), "a\rb_x000D_");
        assert_eq!(
            without_escapes("_x12_xyzw_ _xệ000_ _x"),
            "_x12_xyzw_ _xệ000_ _x"
        );
    }
}
