//! Rows and columns put into a sheet or taken out of it. All that names cells by where they are
//! moves along: formulas in every sheet, names, tables, merged cells, colors that depend on a
//! value, lists to choose from, comments, pictures and charts.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Cursor,
    ops::Range,
};

use roxmltree::Node;

use super::{
    formula::{tokens, Area, Cells, Corner, Token, MOST_COLUMNS, MOST_ROWS},
    formulas::place,
    grid::{called, styled, whole, with_places, Grid},
    results::Place,
    sheets, tables,
};
use crate::{
    edit::{escaped, spliced, Splices},
    package::{child, children, tree, value, Package},
    INVALID,
};

/// Rows or columns that come or go, counted from 1 as they were before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Move {
    pub first: u32,
    pub count: u32,
    pub is_new: bool,
}

/// Where the rows, or the columns, of a sheet end up.
#[derive(Debug, Default)]
pub(super) struct Line(pub Vec<Move>);

impl Line {
    fn is_gone(&self, at: u32) -> bool {
        let mut moves = self.0.iter();
        moves.any(|one| !one.is_new && (one.first..one.first + one.count).contains(&at))
    }

    fn after(&self, at: u32) -> u32 {
        let by = |one: &Move| match one.is_new {
            true if one.first <= at => i64::from(one.count),
            false if one.first <= at => -i64::from(one.count.min(at - one.first)),
            _ => 0,
        };
        (i64::from(at) + self.0.iter().map(by).sum::<i64>()).max(1) as u32
    }

    /// Whether anything between these comes or goes, themselves counted.
    fn is_within(&self, (from, to): (u32, u32)) -> bool {
        self.0.iter().any(|one| match one.is_new {
            true => from < one.first && one.first <= to,
            false => one.first <= to && from < one.first + one.count,
        })
    }

    /// Where this one ends up, or `None` when it goes.
    pub fn place(&self, at: u32) -> Option<u32> {
        (!self.is_gone(at)).then(|| self.after(at))
    }

    /// What is left of these from first to last, one of which may be as far as a sheet goes.
    pub fn span(&self, (from, to): (u32, u32), most: u32) -> Option<(u32, u32)> {
        if (from, to) == (1, most) {
            return Some((from, to));
        }
        let first = (from..=to).find(|at| !self.is_gone(*at))?;
        let last = (first..=to).rev().find(|at| !self.is_gone(*at))?;
        let last = if to == most { most } else { self.after(last) };
        let first = self.after(first);
        (first <= most).then_some((first, last.min(most)))
    }
}

/// What happens to a sheet.
pub(super) struct Shift {
    pub sheet: usize,
    pub name: String,
    pub rows: Line,
    pub columns: Line,
}

impl Shift {
    fn cell(&self, at: Place) -> Option<Place> {
        Some((self.rows.place(at.0)?, self.columns.place(at.1)?))
    }

    fn area(&self, area: Area) -> Option<Area> {
        Some(Area {
            rows: self.rows.span(area.rows, MOST_ROWS)?,
            columns: self.columns.span(area.columns, MOST_COLUMNS)?,
        })
    }

    /// Cells as a file lists them, such as `A1:B2 D4`. `None` when none of them is left.
    fn list(&self, list: &str) -> Option<String> {
        let left = list.split_whitespace().filter_map(|name| {
            let Some(area) = tables::area(name) else {
                return Some(name.to_owned());
            };
            let area = self.area(area)?;
            Some(area.name())
        });
        let left = left.collect::<Vec<_>>().join(" ");
        (!left.is_empty()).then_some(left)
    }

    fn cells(&self, cells: &Cells) -> Option<String> {
        let area = self.area(cells.area())?;
        let part = |old: Option<(u32, bool)>, new: u32| old.map(|(_, fixed)| (new, fixed));
        let Some(to) = cells.to else {
            let from = Corner {
                row: part(cells.from.row, area.rows.0),
                column: part(cells.from.column, area.columns.0),
            };
            return Some(from.write());
        };
        // The corners stay as they were written, also `B9:A1`.
        let pair = |a: Option<(u32, bool)>, b: Option<(u32, bool)>, new: (u32, u32)| {
            let turned = matches!((a, b), (Some((a, _)), Some((b, _))) if a > b);
            let new = if turned { (new.1, new.0) } else { new };
            (part(a, new.0), part(b, new.1))
        };
        let rows = pair(cells.from.row, to.row, area.rows);
        let columns = pair(cells.from.column, to.column, area.columns);
        let corner = |row, column| Corner { row, column }.write();
        Some(format!(
            "{}:{}",
            corner(rows.0, columns.0),
            corner(rows.1, columns.1)
        ))
    }

    /// The numbers from 0 a picture is held by.
    fn anchor(&self, line: &Line, from: u32, to: u32) -> (u32, u32) {
        let span = line.span((from + 1, to + 1), u32::MAX);
        let (first, last) = span.unwrap_or((line.after(from + 1), line.after(from + 1)));
        (first - 1, last - 1)
    }
}

/// A formula of the sheet `own` after the changes, `None` where it stays as it is. The second
/// says whether it reads more or fewer cells than it did.
fn shifted(formula: &str, own: Option<usize>, shifts: &[Shift]) -> Option<(String, bool)> {
    let mut out = String::with_capacity(formula.len());
    let (mut reached, mut is_other) = (0, false);
    for (token, at) in tokens(formula)? {
        let Token::Cells(cells) = token else { continue };
        let shift = match cells.sheet_name() {
            Some(name) => {
                let name = name.to_lowercase();
                shifts
                    .iter()
                    .find(|shift| shift.name.to_lowercase() == name)
            }
            None => shifts.iter().find(|shift| Some(shift.sheet) == own),
        };
        let Some(shift) = shift else { continue };
        out.push_str(&formula[reached..at.start]);
        if let Some(sheet) = cells.sheet {
            out.push_str(&format!("{sheet}!"));
        }
        let area = cells.area();
        is_other |= shift.rows.is_within(area.rows) || shift.columns.is_within(area.columns);
        out.push_str(shift.cells(&cells).as_deref().unwrap_or("#REF!"));
        reached = at.end;
    }
    out.push_str(&formula[reached..]);
    (is_other || out != formula).then_some((out, is_other))
}

/// The workbook after the changes. Formulas that may give something else now lose their result.
pub(super) fn apply(
    mut package: Package<Cursor<&[u8]>>,
    shifts: &[Shift],
) -> Result<Vec<u8>, String> {
    let main = package.main("xl/workbook.xml")?;
    let book_text = package.part(&main)?.ok_or(INVALID)?;
    let book = tree(&book_text).ok_or(INVALID)?;
    let links = package.links(&main)?;
    let listed = sheets(&package, Some(book.root_element()), &links)?;
    for (at, sheet) in listed.iter().enumerate() {
        let text = package.part(&sheet.part)?.ok_or(INVALID)?;
        let text = with_places(text.trim_start_matches('\u{feff}'))?;
        let whole = whole(&text)?;
        let shift = shifts.iter().find(|shift| shift.sheet == at);
        let mut splices = Vec::new();
        if let Some(grid) = Grid::new(&whole, &text, &Default::default()) {
            let last = grid.cells.keys().map(|at| at.1).max();
            let rows_after = grid.rows.keys().next_back().zip(shift);
            let columns_after = last.zip(shift);
            if rows_after.is_some_and(|(row, shift)| shift.rows.after(*row) > MOST_ROWS)
                || columns_after.is_some_and(|(at, shift)| shift.columns.after(at) > MOST_COLUMNS)
            {
                return Err(format!(
                    "\"{}\" would be larger than a sheet can be",
                    sheet.name
                ));
            }
            rows(&grid, at, shift, shifts, &mut splices);
        }
        around(whole.root_element(), at, shift, shifts, &mut splices);
        if !splices.is_empty() {
            package.put(&sheet.part, spliced(&text, splices)?);
        }
        if let Some(shift) = shift {
            beside(&mut package, &sheet.part, shift)?;
        }
    }
    for part in package.names("xl/charts/") {
        let text = package.optional(&part)?;
        let Some(whole) = tree(&text) else { continue };
        let formulas = whole
            .descendants()
            .filter(|node| node.tag_name().name() == "f");
        let splices = formulas.filter_map(|node| formula_text(node, None, shifts));
        let splices: Splices = splices.collect();
        if !splices.is_empty() {
            package.put(&part, spliced(&text, splices)?);
        }
    }
    let names = child(book.root_element(), "definedNames").into_iter();
    let names = names.flat_map(|names| children(names, "definedName"));
    let splices: Splices = names
        .filter_map(|name| formula_text(name, None, shifts))
        .collect();
    if !splices.is_empty() {
        package.put(&main, spliced(&book_text, splices)?);
    }
    Ok(package.save()?)
}

/// The new text of an element that holds a formula.
fn formula_text(
    node: Node,
    own: Option<usize>,
    shifts: &[Shift],
) -> Option<(Range<usize>, String)> {
    let inside = node.children().find(|inside| inside.is_text())?;
    let (new, _) = shifted(inside.text()?, own, shifts)?;
    Some((inside.range(), escaped(&new)))
}

/// The rows and cells of a sheet.
fn rows(grid: &Grid, own: usize, shift: Option<&Shift>, shifts: &[Shift], out: &mut Splices) {
    // Formulas that one cell holds for others are written out where they do not all stay.
    let mut formulas = HashMap::new();
    let mut apart = HashSet::new();
    for (at, held) in &grid.cells {
        let Some(formula) = held
            .content
            .formula
            .as_deref()
            .filter(|text| !text.is_empty())
        else {
            continue;
        };
        let new = shifted(formula, Some(own), shifts);
        let id = held.formula.and_then(|node| value(node, "si"));
        let moves = shift.is_some_and(|shift| shift.cell(*at) != Some(*at));
        if let Some(id) = id.filter(|_| new.is_some() || moves) {
            apart.insert(id);
        }
        formulas.insert(*at, (formula, new));
    }
    for (row, node) in &grid.rows {
        let place = shift.map_or(Some(*row), |shift| shift.rows.place(*row));
        let Some(place) = place else {
            out.push((node.range(), String::new()));
            continue;
        };
        if let Some(name) = node.attribute_node("r").filter(|_| place != *row) {
            out.push((name.range_value(), place.to_string()));
        }
        let is_wide = shift.is_some_and(|shift| !shift.columns.0.is_empty());
        if let Some(spans) = node.attribute_node("spans").filter(|_| is_wide) {
            out.push((spans.range(), String::new()));
        }
    }
    for (at, held) in &grid.cells {
        let place = match shift {
            Some(shift) if shift.rows.is_gone(at.0) => continue,
            Some(shift) => shift.cell(*at),
            None => Some(*at),
        };
        let Some(place) = place else {
            out.push((held.node.range(), String::new()));
            continue;
        };
        if let Some(name) = held.node.attribute_node("r").filter(|_| place != *at) {
            out.push((name.range_value(), called(place)));
        }
        let Some(node) = held.formula else { continue };
        let (old, new) = match formulas.get(at) {
            Some((old, new)) => (*old, new.as_ref()),
            None => ("", None),
        };
        let is_apart = value(node, "si").is_some_and(|id| apart.contains(id));
        if is_apart {
            let x = grid.prefix();
            let text = escaped(new.map_or(old, |new| &new.0));
            out.push((node.range(), format!("<{x}f>{text}</{x}f>")));
        } else {
            for name in ["ref", "r1", "r2"] {
                let attribute = node.attribute_node(name);
                let area = attribute.and_then(|area| shift?.list(area.value()));
                if let (Some(attribute), Some(area)) = (attribute, area) {
                    out.push((attribute.range_value(), area));
                }
            }
            let inside = node.children().find(|inside| inside.is_text());
            if let (Some(inside), Some((new, _))) = (inside, new) {
                out.push((inside.range(), escaped(new)));
            }
        }
        let tells_place = |formula: &str| {
            let formula = formula.to_uppercase();
            ["ROW(", "COLUMN(", "CELL("]
                .iter()
                .any(|name| formula.contains(name))
        };
        let is_other = new.is_some_and(|new| new.1) || (place != *at && tells_place(old));
        let result = child(held.node, "v").filter(|_| is_other);
        if let Some(result) = result {
            out.push((result.range(), String::new()));
        }
    }
    if let Some(shift) = shift {
        added(grid, shift, out);
    }
}

/// Empty rows and cells that look like what they stand beside.
fn added(grid: &Grid, shift: &Shift, out: &mut Splices) {
    let x = grid.prefix();
    let looks = |row: u32| -> Vec<(u32, usize)> {
        let cells = grid.cells.range((row, 0)..(row + 1, 0));
        cells.map(|(at, _)| (at.1, grid.style(*at))).collect()
    };
    for one in shift
        .columns
        .0
        .iter()
        .filter(|one| one.is_new && one.first > 1)
    {
        for row in grid.rows.keys() {
            let Some(place) = shift.rows.place(*row) else {
                continue;
            };
            let Some(beside) = grid.cells.get(&(*row, one.first - 1)) else {
                continue;
            };
            let style = grid.style((*row, one.first - 1));
            if style == 0 {
                continue;
            }
            let first = shift.columns.after(one.first) - one.count;
            let cells = (first..first + one.count).map(|column| {
                format!("<{x}c r=\"{}\"{}/>", called((place, column)), styled(style))
            });
            let end = beside.node.range().end;
            out.push((end..end, cells.collect()));
        }
    }
    for one in shift.rows.0.iter().filter(|one| one.is_new) {
        // Right under a heading a row looks like the rows below it.
        let above = looks(one.first - 1);
        let is_heading = one.first < 3 || {
            let columns =
                |looks: &[(u32, usize)]| looks.iter().map(|look| look.0).collect::<Vec<_>>();
            let second = looks(one.first - 2);
            second != above && {
                let below = looks(one.first);
                columns(&below) == columns(&above) && below == looks(one.first + 1)
            }
        };
        let like = if is_heading { looks(one.first) } else { above };
        let first = shift.rows.after(one.first) - one.count;
        let mut lines = String::new();
        for row in first..first + one.count {
            let cells = like.iter().filter_map(|(column, style)| {
                let column = shift.columns.place(*column).filter(|_| *style != 0)?;
                Some(format!(
                    "<{x}c r=\"{}\"{}/>",
                    called((row, column)),
                    styled(*style)
                ))
            });
            let cells: String = cells.collect();
            if !cells.is_empty() {
                lines.push_str(&format!("<{x}row r=\"{row}\">{cells}</{x}row>"));
            }
        }
        // Below the last row there is nothing to put them before, and no need for them.
        if let Some((_, next)) = grid.rows.range(one.first..).next() {
            out.push((next.range().start..next.range().start, lines));
        }
    }
}

/// Everything of a sheet but its cells.
fn around(root: Node, own: usize, shift: Option<&Shift>, shifts: &[Shift], out: &mut Splices) {
    let mut open: Vec<Node> = root.children().filter(|node| node.is_element()).collect();
    let mut gone = Vec::new();
    while let Some(node) = open.pop() {
        let name = node.tag_name().name();
        if name == "sheetData" {
            continue;
        }
        if matches!(name, "f" | "formula" | "formula1" | "formula2") {
            out.extend(formula_text(node, Some(own), shifts));
            continue;
        }
        if let Some(target) = node
            .attribute_node("location")
            .filter(|_| name == "hyperlink")
        {
            if let Some((new, _)) = shifted(target.value(), Some(own), shifts) {
                out.push((target.range_value(), escaped(&new)));
            }
        }
        if let Some(shift) = shift {
            match name {
                "cols" => {
                    columns(node, &shift.columns, out);
                    continue;
                }
                "brk" => {
                    let is_row = node.parent_element().is_some_and(|list| {
                        list.has_tag_name((
                            list.tag_name().namespace().unwrap_or_default(),
                            "rowBreaks",
                        ))
                    });
                    let line = if is_row { &shift.rows } else { &shift.columns };
                    let id = node.attribute_node("id");
                    if let Some(id) = id {
                        let new = id.value().parse().ok().and_then(|id| line.place(id));
                        if let Some(new) = new {
                            out.push((id.range_value(), new.to_string()));
                        }
                    }
                    continue;
                }
                "sqref" => {
                    let text = node.children().find(|text| text.is_text());
                    let new = text.and_then(|text| shift.list(text.text()?));
                    if let (Some(text), Some(new)) = (text, new) {
                        out.push((text.range(), new));
                    }
                    continue;
                }
                _ => {}
            }
            let is_view = matches!(name, "selection" | "pane" | "dimension" | "sheetView");
            let attributes = ["ref", "sqref", "activeCell", "topLeftCell"];
            let attributes = attributes
                .iter()
                .filter_map(|name| node.attribute_node(*name));
            let attributes: Vec<_> = attributes
                .map(|attribute| (attribute.range_value(), shift.list(attribute.value())))
                .collect();
            let is_gone = attributes.iter().any(|(_, new)| new.is_none());
            // What was several cells made one, and is one cell now.
            let is_single = name == "mergeCell"
                && attributes.iter().any(|(_, new)| {
                    let new = new.as_deref().and_then(tables::area);
                    new.is_some_and(|area| area.is_one())
                });
            let list = child(node, "sqref").and_then(|list| list.text());
            let is_gone = is_gone || list.is_some_and(|list| shift.list(list).is_none());
            if (is_gone && !is_view) || is_single {
                gone.push(node);
                continue;
            }
            out.extend(
                attributes
                    .into_iter()
                    .filter_map(|(at, new)| Some((at, new?))),
            );
        }
        open.extend(node.children().filter(|node| node.is_element()));
    }
    remove(gone, out);
}

/// Takes entries out of their lists, and a list with its last one.
fn remove(gone: Vec<Node>, out: &mut Splices) {
    let mut lists: BTreeMap<_, Vec<Node>> = BTreeMap::new();
    for node in gone {
        lists
            .entry(node.parent().map(|list| list.range().start))
            .or_default()
            .push(node);
    }
    for gone in lists.into_values() {
        let Some(list) = gone[0].parent() else {
            continue;
        };
        let left = list.children().filter(|node| node.is_element()).count() - gone.len();
        if left == 0 {
            out.push((list.range(), String::new()));
            continue;
        }
        if let Some(count) = list.attribute_node("count") {
            out.push((count.range_value(), left.to_string()));
        }
        out.extend(gone.iter().map(|node| (node.range(), String::new())));
    }
}

/// The widths of the columns.
fn columns(list: Node, line: &Line, out: &mut Splices) {
    if line.0.is_empty() {
        return;
    }
    for column in children(list, "col") {
        let (Some(min), Some(max)) = (column.attribute_node("min"), column.attribute_node("max"))
        else {
            continue;
        };
        let (Ok(from), Ok(to)) = (min.value().parse(), max.value().parse::<u32>()) else {
            continue;
        };
        let Some((from, last)) = line.span((from, to), MOST_COLUMNS) else {
            out.push((column.range(), String::new()));
            continue;
        };
        // New columns are as wide as the one before them.
        let more = line.0.iter().find(|one| one.is_new && one.first == to + 1);
        let last = (last + more.map_or(0, |one| one.count)).min(MOST_COLUMNS);
        out.push((min.range_value(), from.to_string()));
        out.push((max.range_value(), last.to_string()));
    }
}

/// Tables, comments and pictures, which have parts of their own.
fn beside(package: &mut Package<Cursor<&[u8]>>, part: &str, shift: &Shift) -> Result<(), String> {
    for link in package.links(part)?.into_values() {
        let text = match link.kind.as_str() {
            "pivotTable" => {
                return Err(format!(
                    "\"{}\" has a pivot table, which only Excel can move: rows and columns \
                     cannot be added or removed there",
                    shift.name
                ));
            }
            "table" | "comments" | "threadedComment" | "drawing" | "vmlDrawing" => {
                package.optional(&link.target)?
            }
            _ => continue,
        };
        let Some(whole) = tree(&text) else { continue };
        let root = whole.root_element();
        let mut out: Splices = Vec::new();
        match link.kind.as_str() {
            "table" => table(root, shift, &mut out)?,
            "drawing" => {
                for frame in root
                    .children()
                    .filter(|node| child(*node, "from").is_some())
                {
                    picture(frame, shift, &mut out);
                }
            }
            "vmlDrawing" => {
                for note in whole
                    .descendants()
                    .filter(|n| n.tag_name().name() == "ClientData")
                {
                    old_note(note, shift, &mut out);
                }
            }
            _ => {
                for note in root.descendants() {
                    let Some(at) = note.attribute_node("ref") else {
                        continue;
                    };
                    match place(at.value()).map(|at| shift.cell(at)) {
                        Some(Some(new)) => out.push((at.range_value(), called(new))),
                        Some(None) => out.push((note.range(), String::new())),
                        None => {}
                    }
                }
            }
        }
        if !out.is_empty() {
            package.put(&link.target, spliced(&text, out)?);
        }
    }
    Ok(())
}

fn table(root: Node, shift: &Shift, out: &mut Splices) -> Result<(), String> {
    let name = value(root, "displayName").unwrap_or_default();
    let Some(area) = value(root, "ref").and_then(tables::area) else {
        return Ok(());
    };
    let new = shift.area(area);
    let width = |area: Area| area.columns.1 - area.columns.0;
    if new.is_none_or(|new| width(new) != width(area)) {
        return Err(format!(
            "The table {name} fills {} of \"{}\", and Excel keeps its columns: add or remove \
             columns outside of it",
            area.name(),
            shift.name
        ));
    }
    let has = |flag: &str, usual: u32| {
        let count = value(root, flag).and_then(|count| count.parse().ok());
        count.unwrap_or(usual) > 0
    };
    let (head, totals) = (has("headerRowCount", 1), has("totalsRowCount", 0));
    let first = area.rows.0 + u32::from(head);
    let last = area.rows.1 - u32::from(totals);
    if head && shift.rows.is_gone(area.rows.0) || (first..=last).all(|row| shift.rows.is_gone(row))
    {
        return Err(format!(
            "The table {name} in {} of \"{}\" needs its row of names and at least one row more",
            area.name(),
            shift.name
        ));
    }
    if totals && shift.rows.is_gone(area.rows.1) {
        return Err(format!(
            "Row {} holds the totals of the table {name}",
            area.rows.1
        ));
    }
    for node in root.descendants() {
        if let Some(at) = node.attribute_node("ref") {
            out.extend(shift.list(at.value()).map(|new| (at.range_value(), new)));
        }
    }
    Ok(())
}

fn picture(frame: Node, shift: &Shift, out: &mut Splices) {
    let part = |corner: Option<Node>, name: &str| {
        let text = child(corner?, name)?
            .children()
            .find(|text| text.is_text())?;
        Some((text.range(), text.text()?.trim().parse::<u32>().ok()?))
    };
    let (from, to) = (child(frame, "from"), child(frame, "to"));
    // It keeps its size, whatever comes between its corners.
    let keeps = value(frame, "editAs") == Some("oneCell");
    for (name, line) in [("row", &shift.rows), ("col", &shift.columns)] {
        let Some((at, first)) = part(from, name) else {
            continue;
        };
        let Some((end, last)) = part(to, name) else {
            out.push((at, shift.anchor(line, first, first).0.to_string()));
            continue;
        };
        let new = shift.anchor(line, first, last.max(first));
        let last = if keeps {
            new.0 + last.saturating_sub(first)
        } else {
            new.1
        };
        out.push((at, new.0.to_string()));
        out.push((end, last.to_string()));
    }
}

/// The frame of a comment, which programs before Excel 2007 drew.
fn old_note(note: Node, shift: &Shift, out: &mut Splices) {
    let text = |name: &str| {
        let text = child(note, name)?.children().find(|text| text.is_text())?;
        Some((text.range(), text.text()?.trim()))
    };
    let number = |name: &str| {
        let (at, text) = text(name)?;
        Some((at, text.parse::<u32>().ok()?))
    };
    if let (Some((row_at, row)), Some((column_at, column))) = (number("Row"), number("Column")) {
        let Some(new) = shift.cell((row + 1, column + 1)) else {
            let shape = note.parent_element().unwrap_or(note);
            out.push((shape.range(), String::new()));
            return;
        };
        out.push((row_at, (new.0 - 1).to_string()));
        out.push((column_at, (new.1 - 1).to_string()));
    }
    if let Some((at, anchor)) = text("Anchor") {
        let numbers: Option<Vec<u32>> = anchor
            .split(',')
            .map(|number| number.trim().parse().ok())
            .collect();
        if let Some([a, b, c, d, e, f, g, h]) = numbers.as_deref() {
            let columns = shift.anchor(&shift.columns, *a, (*a).max(*e));
            let rows = shift.anchor(&shift.rows, *c, (*c).max(*g));
            let (a, c, e, g) = (columns.0, rows.0, columns.1, rows.1);
            out.push((at, format!("{a}, {b}, {c}, {d}, {e}, {f}, {g}, {h}")));
        }
    }
}
