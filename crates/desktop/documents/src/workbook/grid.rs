//! The cells of a sheet as its part has them, and the part with others in it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
};

use roxmltree::{Document, Node};

use super::{
    Shared,
    entry::Entry,
    formula::{self, Area},
    formulas::{letters, place},
    results::{Content, Given, Place},
    tables, without_escapes,
};
use crate::{
    INVALID, TOO_LARGE,
    edit::{Splices, escaped, spliced},
    package::{child, children, tree, value},
};

/// A sheet's part as a tree.
pub(super) fn whole(text: &str) -> Result<Document<'_>, String> {
    let is_large = text.len() > 1 << 20;
    let why = if is_large { TOO_LARGE } else { INVALID };
    Ok(tree(text).ok_or(why)?)
}

/// The sheet with the name of every row and cell, which a program may leave out.
pub(super) fn with_places(text: &str) -> Result<String, String> {
    let tree = whole(text)?;
    let Some(data) = child(tree.root_element(), "sheetData") else {
        return Ok(text.to_owned());
    };
    let mut splices: Splices = Vec::new();
    let mut name = |node: Node, name: &str| {
        let start = node.range().start;
        let end = text[start..]
            .find([' ', '/', '>', '\n', '\r', '\t'])
            .unwrap_or(1)
            + start;
        splices.push((end..end, format!(" r=\"{name}\"")));
    };
    let mut row = 0;
    for line in children(data, "row") {
        match value(line, "r").and_then(|r| r.parse().ok()) {
            Some(own) => row = own,
            None => {
                row += 1;
                name(line, &row.to_string());
            }
        }
        let mut column = 0;
        for cell in children(line, "c") {
            match value(cell, "r").and_then(place) {
                Some((_, own)) => column = own,
                None => {
                    column += 1;
                    name(cell, &called((row, column)));
                }
            }
        }
    }
    if splices.is_empty() {
        return Ok(text.to_owned());
    }
    spliced(text, splices)
}

/// A formula as the file has it: the element, or what is to go into a new one.
pub(super) enum Written {
    Element(String),
    Text(formula::Checked),
}

/// The cells of a sheet and where they are in its part.
pub(super) struct Grid<'a> {
    text: &'a str,
    data: Node<'a, 'a>,
    pub rows: BTreeMap<u32, Node<'a, 'a>>,
    pub cells: BTreeMap<Place, Held<'a>>,
    /// Cells made one, and those of a formula that fills them together.
    merged: Vec<Area>,
    pub filled: Vec<(Place, Area)>,
}

pub(super) struct Held<'a> {
    pub node: Node<'a, 'a>,
    pub content: Content,
    /// The element of its formula.
    pub formula: Option<Node<'a, 'a>>,
}

impl<'a> Grid<'a> {
    pub(crate) fn new(tree: &'a Document<'a>, text: &'a str, strings: &Shared) -> Option<Self> {
        let root = tree.root_element();
        let data = child(root, "sheetData")?;
        let merged = child(root, "mergeCells").into_iter();
        let merged = merged.flat_map(|merged| children(merged, "mergeCell"));
        let mut grid = Self {
            text,
            data,
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
            merged: merged
                .filter_map(|cells| tables::area(value(cells, "ref")?))
                .collect(),
            filled: Vec::new(),
        };
        // Formulas written once for all the cells they were filled into.
        let mut shared: HashMap<&str, (Place, String)> = HashMap::new();
        for row in children(data, "row") {
            grid.rows.insert(value(row, "r")?.parse().ok()?, row);
            for cell in children(row, "c") {
                let at = place(value(cell, "r")?)?;
                let formula = child(cell, "f");
                let own = formula
                    .and_then(|formula| formula.text())
                    .unwrap_or_default();
                let own = without_escapes(own).into_owned();
                let kind = formula.and_then(|formula| value(formula, "t"));
                let area = formula.and_then(|formula| tables::area(value(formula, "ref")?));
                let says = match (kind, formula.and_then(|formula| value(formula, "si"))) {
                    (Some("shared"), Some(id)) if own.is_empty() => {
                        let first = shared.get(id);
                        first.and_then(|(from, text)| {
                            let step = |to: u32, from: u32| i64::from(to) - i64::from(from);
                            formula::moved(text, step(at.0, from.0), step(at.1, from.1))
                        })
                    }
                    (Some("shared"), Some(id)) => {
                        shared.insert(id, (at, own.clone()));
                        Some(own)
                    }
                    _ => formula.map(|_| own),
                };
                if let (Some("array" | "dataTable"), Some(area)) = (kind, area) {
                    grid.filled.push((at, area));
                }
                let content = Content {
                    value: held(cell, strings),
                    formula: says,
                };
                let held = Held {
                    node: cell,
                    content,
                    formula,
                };
                grid.cells.insert(at, held);
            }
        }
        Some(grid)
    }

    pub(crate) fn contents(&self) -> BTreeMap<Place, Content> {
        let all = self.cells.iter();
        let all = all.filter(|(_, held)| held.content != Content::default());
        all.map(|(at, held)| (*at, held.content.clone())).collect()
    }

    pub(crate) fn can_change(
        &self,
        at: Place,
        to_nothing: bool,
        is_asked: impl Fn(Place) -> bool,
    ) -> Result<(), String> {
        let first = |area: &Area| (area.rows.0, area.columns.0);
        if let Some(merged) = self.merged.iter().find(|area| area.has(at.0, at.1)) {
            let first = first(merged);
            if first != at && !to_nothing {
                return Err(format!(
                    "{} is one cell with {}: write to {} instead",
                    called(at),
                    merged.name(),
                    called(first)
                ));
            }
        }
        if let Some((_, area)) = self.filled.iter().find(|(_, area)| area.has(at.0, at.1)) {
            let mut cells = self.cells.keys().filter(|cell| area.has(cell.0, cell.1));
            if !cells.all(|cell| is_asked(*cell)) {
                return Err(format!(
                    "{} is filled by the formula in {}, and Excel does not let one of the cells \
                     {} change alone",
                    called(at),
                    called(first(area)),
                    area.name()
                ));
            }
        }
        Ok(())
    }

    /// The style of a cell the sheet has.
    pub(crate) fn style(&self, at: Place) -> usize {
        self.style_among(at, |_| false)
    }

    /// The style of a cell. A new one under others in a column looks like them, also where
    /// other new ones are between.
    pub(crate) fn style_among(&self, at: Place, is_new: impl Fn(Place) -> bool) -> usize {
        let of = |node: Node| value(node, "s").and_then(|style| style.parse::<usize>().ok());
        let held = |row: Option<u32>| self.cells.get(&(row?, at.1));
        if let Some(own) = held(Some(at.0)) {
            return of(own.node).unwrap_or(0);
        }
        let mut last = at.0 - 1;
        while held(Some(last)).is_none() && is_new((last, at.1)) {
            last -= 1;
        }
        let above = held(Some(last));
        // The first cell under one that stands alone is under its heading.
        if let (Some(above), Some(_)) = (above, held(last.checked_sub(1))) {
            return of(above.node).unwrap_or(0);
        }
        let row = self.rows.get(&at.0);
        if let Some(style) = row.and_then(|row| of(*row)) {
            return style;
        }
        let columns = self.data.parent().and_then(|sheet| child(sheet, "cols"));
        let columns = columns
            .into_iter()
            .flat_map(|columns| children(columns, "col"));
        let mut columns = columns.filter_map(|column| {
            let part = |name: &str| value(column, name)?.parse::<u32>().ok();
            let is_here = (part("min")?..=part("max")?).contains(&at.1);
            is_here.then(|| part("style"))?
        });
        columns.next().map_or(0, |style| style as usize)
    }

    /// The names for cells, tags and so on of this part, such as `x:`.
    pub(crate) fn prefix(&self) -> &'a str {
        let start = self.data.range().start + 1;
        let name = self.text[start..].split("sheetData").next();
        name.unwrap_or_default()
    }

    fn shared_id(held: &Held<'a>) -> Option<&'a str> {
        let formula = held.formula?;
        let is_shared = value(formula, "t") == Some("shared");
        value(formula, "si").filter(|_| is_shared)
    }

    /// The formula of a cell as the file has it, or with another text.
    pub(crate) fn formula(&self, at: Place, new: Option<&str>) -> Option<Written> {
        let held = self.cells.get(&at)?;
        let element = held.formula?;
        let whole = self.text[element.range()].to_owned();
        let Some(new) = new else {
            return Some(Written::Element(whole));
        };
        let text = element.children().find(|inside| inside.is_text());
        if let Some(text) = text.filter(|_| Self::shared_id(held).is_none()) {
            let start = element.range().start;
            let at = text.range().start - start..text.range().end - start;
            let whole = spliced(&whole, vec![(at, escaped(new))]).ok()?;
            return Some(Written::Element(whole));
        }
        Some(Written::Text(formula::Checked {
            text: new.to_owned(),
            is_array: false,
        }))
    }

    /// Other cells whose formula is written at one of these.
    pub(crate) fn sharing(&self, with: &BTreeSet<Place>) -> Vec<Place> {
        let held = with.iter().filter_map(|at| self.cells.get(at));
        let first = held.filter(|held| held.formula.is_some_and(|f| f.has_attribute("ref")));
        let gone: HashSet<&str> = first.filter_map(Self::shared_id).collect();
        let others = self.cells.iter().filter(|(at, held)| {
            !with.contains(at) && Self::shared_id(held).is_some_and(|id| gone.contains(id))
        });
        others.map(|(at, _)| *at).collect()
    }

    /// The cells that the formula in this one fills, itself left out.
    pub(crate) fn filled_by(&self, at: Place) -> impl Iterator<Item = Place> + '_ {
        let areas = self.filled.iter().filter(move |(anchor, _)| *anchor == at);
        areas.flat_map(move |(_, area)| {
            let held = self.cells.keys().filter(|cell| area.has(cell.0, cell.1));
            held.copied().filter(move |cell| *cell != at)
        })
    }

    /// A cell without what it held.
    pub(crate) fn emptied(&self, at: Place) -> String {
        let (x, name) = (self.prefix(), called(at));
        format!("<{x}c r=\"{name}\"{}/>", styled(self.style(at)))
    }

    /// A cell with a formula and what it gives.
    pub(crate) fn written(
        &self,
        at: Place,
        style: usize,
        formula: &Written,
        given: Option<Given>,
    ) -> String {
        let (x, name) = (self.prefix(), called(at));
        let mut look = styled(style);
        let formula = match formula {
            Written::Element(element) => {
                // One that fills the cells it needs says so there.
                let fills = self.cells.get(&at).and_then(|held| value(held.node, "cm"));
                look.extend(fills.map(|id| format!(" cm=\"{id}\"")));
                element.clone()
            }
            Written::Text(formula) => {
                let array = format!(" t=\"array\" ref=\"{name}\"");
                let array = if formula.is_array { &array } else { "" };
                format!("<{x}f{array}>{}</{x}f>", escaped(&formula.text))
            }
        };
        let (kind, value) = match given {
            Some(Given::Number(number)) => ("", digits(number)),
            Some(Given::Bool(yes)) => (" t=\"b\"", u8::from(yes).to_string()),
            Some(Given::Fault(fault)) => (" t=\"e\"", fault),
            Some(Given::Text(text)) => (" t=\"str\"", escaped(&with_escapes(&text))),
            None => return format!("<{x}c r=\"{name}\"{look}>{formula}</{x}c>"),
        };
        format!("<{x}c r=\"{name}\"{look}{kind}>{formula}<{x}v>{value}</{x}v></{x}c>")
    }

    /// A cell with what was typed into it, or `None` where there was and will be nothing.
    pub(crate) fn entered(
        &self,
        at: Place,
        entry: &Entry,
        style: usize,
        given: Option<Given>,
    ) -> Option<String> {
        let (x, name) = (self.prefix(), called(at));
        let start = format!("<{x}c r=\"{name}\"{}", styled(style));
        Some(match entry {
            Entry::Empty => {
                self.cells.get(&at)?;
                format!("{start}/>")
            }
            Entry::Formula(formula) => {
                let formula = Written::Text(formula.clone());
                self.written(at, style, &formula, given)
            }
            Entry::Value(Given::Number(number), _) => {
                format!("{start}><{x}v>{}</{x}v></{x}c>", digits(*number))
            }
            Entry::Value(Given::Bool(yes), _) => {
                format!("{start} t=\"b\"><{x}v>{}</{x}v></{x}c>", u8::from(*yes))
            }
            Entry::Value(Given::Text(text) | Given::Fault(text), _) => format!(
                "{start} t=\"inlineStr\"><{x}is><{x}t xml:space=\"preserve\">{}</{x}t></{x}is></{x}c>",
                escaped(&with_escapes(text))
            ),
        })
    }

    /// The part with these cells in it.
    pub(crate) fn with(&self, cells: BTreeMap<Place, Option<String>>) -> Result<String, String> {
        let x = self.prefix();
        let mut splices: Splices = Vec::new();
        let mut by_row: BTreeMap<u32, Vec<(u32, String)>> = BTreeMap::new();
        for ((row, column), new) in cells {
            if let Some(new) = new {
                by_row.entry(row).or_default().push((column, new));
            }
        }
        let mut reach = by_row
            .iter()
            .flat_map(|(row, cells)| cells.iter().map(|(column, _)| (*row, *column)));
        let corner = reach
            .clone()
            .fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        let first = reach.next();
        let mut added = String::new();
        for (row, new) in by_row {
            let Some(node) = self.rows.get(&row) else {
                let cells: String = new.into_iter().map(|(_, cell)| cell).collect();
                let line = format!("<{x}row r=\"{row}\">{cells}</{x}row>");
                match self.rows.range(row..).next() {
                    Some((_, next)) => {
                        let start = next.range().start;
                        splices.push((start..start, line));
                    }
                    None => added.push_str(&line),
                }
                continue;
            };
            if let Some(spans) = node.attribute_node("spans") {
                splices.push((spans.range(), String::new()));
            }
            let mut last = String::new();
            for (column, cell) in new {
                if let Some(old) = self.cells.get(&(row, column)) {
                    splices.push((old.node.range(), cell));
                    continue;
                }
                let after = (row, column)..(row + 1, 0);
                match self.cells.range(after).next() {
                    Some((_, next)) => {
                        let start = next.node.range().start;
                        splices.push((start..start, cell));
                    }
                    None => last.push_str(&cell),
                }
            }
            if !last.is_empty() {
                splices.push(self.at_end(*node, last, "row"));
            }
        }
        if !added.is_empty() {
            splices.push(self.at_end(self.data, added, "sheetData"));
        }
        // How far the sheet goes, which some programs believe.
        let size = self
            .data
            .parent()
            .and_then(|sheet| child(sheet, "dimension"));
        let size = size.and_then(|size| size.attribute_node("ref"));
        if let (Some(size), Some(first)) = (size, first)
            && let Some(area) = tables::area(size.value())
        {
            let (rows, columns) = (area.rows, area.columns);
            let from = (rows.0.min(first.0), columns.0.min(first.1));
            let to = (rows.1.max(corner.0), columns.1.max(corner.1));
            let new = format!("{}{}:{}{}", letters(from.1), from.0, letters(to.1), to.0);
            splices.push((size.range_value(), new));
        }
        spliced(self.text, splices)
    }

    fn at_end(&self, node: Node, new: String, name: &str) -> (Range<usize>, String) {
        match node.last_child() {
            Some(last) => (last.range().end..last.range().end, new),
            None => {
                let x = self.prefix();
                let open = &self.text[node.range()];
                let open = open
                    .split('>')
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('/');
                (node.range(), format!("{open}>{new}</{x}{name}>"))
            }
        }
    }
}

pub(super) fn called(at: Place) -> String {
    format!("{}{}", letters(at.1), at.0)
}

pub(super) fn styled(style: usize) -> String {
    match style {
        0 => String::new(),
        style => format!(" s=\"{style}\""),
    }
}

/// What a cell holds as the file has it.
fn held(cell: Node, strings: &Shared) -> Option<Given> {
    let own = child(cell, "v").map(|v| v.text().unwrap_or_default());
    let kind = value(cell, "t").unwrap_or("n");
    if kind == "inlineStr" {
        let text = child(cell, "is")?.descendants();
        let text = text.filter(|part| part.tag_name().name() == "t");
        let text: String = text.filter_map(|part| part.text()).collect();
        return Some(Given::Text(without_escapes(&text).into_owned()));
    }
    let own = own?;
    Some(match kind {
        "s" => {
            let text = strings.get(own.trim().parse().ok()?)?;
            Given::Text(without_escapes(text).into_owned())
        }
        "b" => Given::Bool(own.trim() == "1"),
        "e" => Given::Fault(own.trim().to_owned()),
        "n" => Given::Number(own.trim().parse().ok()?),
        _ => Given::Text(without_escapes(own).into_owned()),
    })
}

/// A number with all it takes to read it back the same.
fn digits(number: f64) -> String {
    match number.abs() {
        size if size != 0.0 && !(1e-5..1e15).contains(&size) => format!("{number:E}"),
        _ => format!("{number}"),
    }
}

/// A text with codes for the letters XML cannot hold, and for what would read as such a code.
pub(super) fn with_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, letter) in text.char_indices() {
        let is_code = letter == '_' && without_escapes(&text[at..]) != text[at..];
        match letter {
            '_' if is_code && text[at..].starts_with("_x") => out.push_str("_x005F_"),
            '\t' | '\n' => out.push(letter),
            '\0'..='\u{1f}' => out.push_str(&format!("_x{:04X}_", u32::from(letter))),
            letter => out.push(letter),
        }
    }
    out
}
