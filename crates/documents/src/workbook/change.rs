//! New values and formulas for cells of a workbook. Everything else in the file stays as it is,
//! but for what Excel would not find right any more: the results of formulas that read those
//! cells, the names of a table's columns, and the order Excel worked formulas out in.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Cursor,
};

use roxmltree::Node;

use super::{
    entry::Entry,
    formula::{moved, tokens, Token},
    grid::{called, whole, with_escapes, with_places, Grid},
    plan::{Plan, Typed},
    results::{self, Book, Content, Given, Place, WorkOut},
    shared, sheets, shift,
    styles::Styles,
    tables::{self, Table},
    Sheet,
};
use crate::{
    edit::{escaped, spliced, Splices},
    package::{child, children, is_on, tree, value, Package},
    INVALID,
};

const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const SHEET_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";

/// A workbook with its changes.
pub struct Changed {
    pub file: Vec<u8>,
    /// What came of them that nobody asked for, a sentence each.
    pub notes: Vec<String>,
}

/// Puts a value or a formula into each cell of `changes`, named like `B2`, `B2:B9` or
/// `Costs!B2`. A value is what someone types into the cell: `=SUM(B2:B9)`, `1500000`, `12%`,
/// `2026-12-24`, a text, or nothing to empty it. A sheet that is not there is added. Whole rows
/// and columns, such as `5:6` or `C:C`, take `insert` or `delete`; that comes first, and cells
/// are called as they are after it.
pub fn set_cells(
    source: &[u8],
    changes: &[(String, String)],
    work_out: WorkOut,
) -> Result<Changed, String> {
    let plan = Plan::new(changes)?;
    let mut package = Package::open(Cursor::new(source))?;
    if package.has("_xmlsignatures/") {
        return Err("This file is signed, and a change would break the signature".into());
    }
    if !plan.has_lines() {
        return fill(package, &plan, work_out);
    }
    let main = package.main("xl/workbook.xml")?;
    let text = package.part(&main)?.ok_or(INVALID)?;
    let book = tree(&text).ok_or(INVALID)?;
    let links = package.links(&main)?;
    let listed = sheets(&package, Some(book.root_element()), &links)?;
    let moved = shift::apply(package, &plan.shifts(&listed)?)?;
    fill(
        Package::open(Cursor::new(moved.as_slice()))?,
        &plan,
        work_out,
    )
}

fn fill(
    mut package: Package<Cursor<&[u8]>>,
    plan: &Plan,
    work_out: WorkOut,
) -> Result<Changed, String> {
    let main = package.main("xl/workbook.xml")?;
    let book_text = package.part(&main)?.ok_or(INVALID)?;
    let book_tree = tree(&book_text).ok_or(INVALID)?;
    let root = book_tree.root_element();
    let links = package.links(&main)?;
    let part = |kind: &str| {
        let link = links.values().find(|link| link.kind == kind);
        link.map(|link| link.target.clone())
    };
    let mut listed = sheets(&package, Some(root), &links)?;
    let there = listed.len();
    let mut typed = plan.typed(&mut listed)?;
    let from_1904 = child(root, "workbookPr")
        .and_then(|look| value(look, "date1904"))
        .is_some_and(|flag| is_on(Some(flag)));

    let strings = part("sharedStrings").unwrap_or_else(|| "xl/sharedStrings.xml".into());
    let strings = package.stream(&strings, |part| shared(part))?;
    let strings = strings.unwrap_or_default();
    let mut texts = Vec::new();
    for (at, sheet) in listed.iter().enumerate() {
        texts.push(if at < there {
            let text = package.part(&sheet.part)?.ok_or(INVALID)?;
            with_places(text.trim_start_matches('\u{feff}'))?
        } else {
            let main = root.tag_name().namespace().unwrap_or_default();
            format!("<worksheet xmlns=\"{main}\"><sheetData/></worksheet>")
        });
    }
    let trees = texts.iter().map(|text| whole(text));
    let trees = trees.collect::<Result<Vec<_>, _>>()?;
    let mut grids = Vec::new();
    let mut before = Book {
        names: names(root),
        ..Default::default()
    };
    for (at, sheet) in listed.iter().enumerate() {
        // Without cells it is, say, one chart.
        let grid = Grid::new(&trees[at], &texts[at], &strings);
        let cells = grid.as_ref().map(Grid::contents).unwrap_or_default();
        before.sheets.push((sheet.name.clone(), cells));
        let filled = grid.iter().flat_map(|grid| &grid.filled);
        before
            .filled
            .extend(filled.map(|(anchor, area)| (at, *anchor, *area)));
        before
            .tables
            .extend(tables::on_sheet(&mut package, at, &sheet.part)?);
        grids.push(grid);
    }
    before.forget_noughts();
    for ((sheet, at), says) in &typed {
        let name = &listed[*sheet].name;
        let grid = grids[*sheet].as_ref();
        let grid = grid.ok_or_else(|| format!("The sheet \"{name}\" has no cells"))?;
        grid.can_change(*at, says.is_empty(), |cell| {
            typed.contains_key(&(*sheet, cell))
        })?;
    }

    let mut after = Book {
        names: before.names.clone(),
        sheets: before.sheets.clone(),
        filled: before.filled.clone(),
        ..Default::default()
    };
    let columns = head_tables(&mut package, &before.tables, &mut typed, &mut after)?;
    // Formulas that call a column by another name now.
    let mut reworded: BTreeSet<(usize, Place)> = BTreeSet::new();
    if !columns.is_empty() {
        for (sheet, (_, cells)) in after.sheets.iter_mut().enumerate() {
            for (at, cell) in cells {
                let own = cell
                    .formula
                    .as_mut()
                    .filter(|_| !typed.contains_key(&(sheet, *at)));
                if let Some(own) = own {
                    if let Some(new) = columns.renamed(own) {
                        *own = new;
                        reworded.insert((sheet, *at));
                    }
                }
            }
        }
    }
    let mut notes = Vec::new();
    let filled = fill_columns(&after, &mut typed);
    if !filled.is_empty() {
        let cells = said(&after, &filled);
        notes.push(format!(
            "{cells} took the formula of the rest of the column"
        ));
    }

    // What the cells are to hold.
    let styles_part = part("styles");
    let styles = package.optional(styles_part.as_deref().unwrap_or_default())?;
    let mut styles = Styles::new(&styles);
    let mut entries: BTreeMap<(usize, Place), (Entry, usize)> = BTreeMap::new();
    for ((sheet, at), says) in &typed {
        let Some(grid) = &grids[*sheet] else { continue };
        let style = grid.style_among(*at, |cell| typed.contains_key(&(*sheet, cell)));
        let entry = match says.strip_prefix('=').filter(|formula| !formula.is_empty()) {
            Some(formula) => {
                let formula = known(formula, *sheet, *at, &after)
                    .map_err(|why| format!("{}: {why}", called(*at)))?;
                Entry::new(&format!("={formula}"), false, from_1904)?
            }
            None => Entry::new(says, styles.is_text(style), from_1904)?,
        };
        let content = match &entry {
            Entry::Empty => Content::default(),
            Entry::Value(value, _) => Content {
                value: Some(value.clone()),
                formula: None,
            },
            Entry::Formula(formula) => Content {
                value: None,
                formula: Some(formula.text.clone()),
            },
        };
        let style = styles.fitting(style, &entry);
        after.sheets[*sheet].1.insert(*at, content);
        entries.insert((*sheet, *at), (entry, style));
    }
    after
        .filled
        .retain(|(sheet, at, _)| !entries.contains_key(&(*sheet, *at)));
    let changed: Vec<_> = entries.keys().copied().collect();
    let results = results::after(&before, &after, &changed, work_out);
    for (at, grid) in grids.iter().enumerate() {
        let Some(grid) = grid else { continue };
        let on_sheet = |(sheet, place): &(usize, Place)| (*sheet == at).then_some(*place);
        let asked: BTreeSet<Place> = entries.keys().filter_map(on_sheet).collect();
        let mut others: BTreeSet<Place> = reworded.iter().filter_map(on_sheet).collect();
        let written_anew: BTreeSet<Place> = asked.union(&others).copied().collect();
        others.extend(grid.sharing(&written_anew));
        let mut cells: BTreeMap<Place, Option<String>> = BTreeMap::new();
        let had = |place: &Place| grid.cells.get(place)?.content.value.clone();
        for place in &others {
            let text = after.sheets[at]
                .1
                .get(place)
                .and_then(|cell| cell.formula.as_deref());
            if let Some(formula) = grid.formula(*place, text) {
                let given = results.get(&(at, *place)).cloned();
                let given = given.unwrap_or_else(|| had(place));
                let new = grid.written(*place, grid.style(*place), &formula, given);
                cells.insert(*place, Some(new));
            }
        }
        for (place, given) in results
            .iter()
            .filter_map(|(at, given)| Some((on_sheet(at)?, given)))
        {
            if asked.contains(&place) {
                continue;
            }
            if given.is_none() {
                // What the formula filled besides its own cell is not known either.
                let filled = grid.filled_by(place).filter(|cell| !asked.contains(cell));
                cells.extend(filled.map(|cell| (cell, Some(grid.emptied(cell)))));
            }
            if had(&place) != *given && !others.contains(&place) {
                let formula = grid.formula(place, None);
                let new = formula
                    .map(|formula| grid.written(place, grid.style(place), &formula, given.clone()));
                cells.extend(new.map(|new| (place, Some(new))));
            }
        }
        for ((sheet, place), (entry, style)) in &entries {
            if *sheet == at {
                let given = results.get(&(at, *place)).cloned().flatten();
                cells.insert(*place, grid.entered(*place, entry, *style, given));
            }
        }
        if at >= there || !cells.is_empty() {
            package.put(&listed[at].part, grid.with(cells)?);
        }
    }
    if let (Some(part), Some(text)) = (&styles_part, styles.finish()?) {
        package.put(part, text);
    }
    let mut book: Splices = Vec::new();
    let named = child(root, "definedNames").into_iter();
    for name in named.flat_map(|names| children(names, "definedName")) {
        let text = name.children().find(|inside| inside.is_text());
        let new = text.and_then(|text| Some((text.range(), columns.renamed(text.text()?)?)));
        book.extend(new.map(|(at, new)| (at, escaped(&new))));
    }
    if there < listed.len() {
        let new = &listed[there..];
        add_sheets(&mut package, &main, root, &book_text, new, &mut book)?;
        let names: Vec<_> = new
            .iter()
            .map(|sheet| format!("\"{}\"", sheet.name))
            .collect();
        notes.push(format!(
            "There was no sheet {}, so it was added",
            names.join(" or ")
        ));
    }
    work_out_again(root, &book_text, &mut book);
    package.put(&main, spliced(&book_text, book)?);
    if let Some(chain) = part("calcChain") {
        drop_part(&mut package, &main, &chain)?;
    }
    notes.extend(outcome(&before, &after, &results));
    let file = package.save()?;
    // It has to be whole for the next one who reads it.
    let mut again = crate::Written::new(1 << 20);
    super::read(&mut Package::open(Cursor::new(&file))?, &mut again)?;
    Ok(Changed { file, notes })
}

/// Names cells for a sentence.
fn said(book: &Book, cells: &[(usize, Place)]) -> String {
    const MOST: usize = 12;
    let names = cells
        .iter()
        .take(MOST)
        .map(|(sheet, at)| match book.sheets.len() {
            1 => called(*at),
            _ => format!("{}!{}", book.sheets[*sheet].0, called(*at)),
        });
    let names = names.collect::<Vec<_>>().join(", ");
    match cells.len().saturating_sub(MOST) {
        0 => names,
        more => format!("{names} and {more} more"),
    }
}

/// Formulas that went wrong, and those left to Excel.
fn outcome(
    before: &Book,
    after: &Book,
    results: &BTreeMap<(usize, Place), Option<Given>>,
) -> Vec<String> {
    let mut faults: BTreeMap<&str, Vec<(usize, Place)>> = BTreeMap::new();
    let mut waiting = Vec::new();
    for (at, given) in results {
        let had = before.sheets.get(at.0).and_then(|sheet| sheet.1.get(&at.1));
        match given {
            None => waiting.push(*at),
            Some(Given::Fault(fault))
                if had.and_then(|had| had.value.as_ref()) != given.as_ref() =>
            {
                faults.entry(fault).or_default().push(*at);
            }
            Some(_) => {}
        }
    }
    let faults = faults.into_iter();
    let mut notes: Vec<_> = faults
        .map(|(fault, cells)| format!("{fault} is now in {}", said(after, &cells)))
        .collect();
    if !waiting.is_empty() {
        let cells = said(after, &waiting);
        notes.push(format!(
            "Without a result until Excel opens the file: {cells}"
        ));
    }
    notes
}

/// The formula with its tables called as a file needs it. Excel does not open a file with a
/// formula that reads a sheet it does not have.
fn known(formula: &str, sheet: usize, at: Place, book: &Book) -> Result<String, String> {
    let mut here = book.tables.iter();
    let here = here.find(|table| table.sheet == sheet && table.area.has(at.0, at.1));
    let formula = tables::written(formula, &book.tables, here)?;
    for (token, _) in tokens(&formula).unwrap_or_default() {
        let Token::Cells(cells) = token else { continue };
        let Some(name) = cells.sheet_name() else {
            continue;
        };
        let is_there = |sheet: &(String, _)| sheet.0.to_lowercase() == name.to_lowercase();
        if !book.sheets.iter().any(is_there) {
            let names: Vec<_> = book.sheets.iter().map(|sheet| sheet.0.as_str()).collect();
            return Err(format!(
                "there is no sheet \"{name}\" to read from, only {}",
                names.join(", ")
            ));
        }
    }
    Ok(formula)
}

/// What the names people gave stand for.
fn names(book: Node) -> HashMap<(Option<usize>, String), String> {
    let names = child(book, "definedNames").into_iter();
    let names = names.flat_map(|names| children(names, "definedName"));
    let names = names.filter_map(|name| {
        let sheet = value(name, "localSheetId").and_then(|sheet| sheet.parse().ok());
        Some((
            (sheet, value(name, "name")?.to_lowercase()),
            name.text()?.to_owned(),
        ))
    });
    names.collect()
}

/// Columns of tables that got another name.
struct Renamed(Vec<(String, String, String)>);

impl Renamed {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn renamed(&self, formula: &str) -> Option<String> {
        let mut new: Option<String> = None;
        for (table, old, name) in &self.0 {
            let changed = tables::renamed(new.as_deref().unwrap_or(formula), table, old, name);
            new = changed.or(new);
        }
        new
    }
}

/// Puts the tables after the changes into `after`: a column is called what the cell over it
/// says, and rows right under a table become its own, as when they are typed in Excel.
fn head_tables(
    package: &mut Package<Cursor<&[u8]>>,
    before: &[Table],
    typed: &mut Typed,
    after: &mut Book,
) -> Result<Renamed, String> {
    let mut all = Renamed(Vec::new());
    for table in before {
        let (rows, columns) = (table.area.rows, table.area.columns);
        let mut new = table.clone();
        for column in (columns.0..=columns.1).filter(|_| table.has_head) {
            let Some(says) = typed.get_mut(&(table.sheet, (rows.0, column))) else {
                continue;
            };
            let name = says.strip_prefix('\'').unwrap_or(says).to_owned();
            let cell = called((rows.0, column));
            if name.trim().is_empty() || says.starts_with('=') {
                return Err(format!(
                    "{cell} is the name of a column of the table {} and needs a text",
                    table.name
                ));
            }
            // Also a number is a text there.
            *says = format!("'{name}");
            new.columns[(column - columns.0) as usize] = name;
        }
        let names = new.columns.iter().map(|name| name.to_lowercase());
        let names: BTreeSet<_> = names.collect();
        if names.len() < new.columns.len() && new.columns != table.columns {
            return Err(format!(
                "Two columns of the table {} have one name",
                table.name
            ));
        }
        let is_more = |row: u32| {
            let cells =
                (columns.0..=columns.1).filter_map(|at| typed.get(&(table.sheet, (row, at))));
            cells.into_iter().any(|says| !says.is_empty())
        };
        if !table.has_totals {
            new.area.rows.1 += (rows.1 + 1..).take_while(|row| is_more(*row)).count() as u32;
        }
        let pairs = table.columns.iter().zip(&new.columns);
        let pairs = pairs.filter(|(old, new)| old != new);
        all.0
            .extend(pairs.map(|(old, new)| (table.name.clone(), old.clone(), new.clone())));
        after.tables.push(new);
    }
    for (old, new) in before.iter().zip(&after.tables) {
        let text = package.optional(&old.part)?;
        let whole = tree(&text).ok_or(INVALID)?;
        let root = whole.root_element();
        let mut splices: Splices = Vec::new();
        let heads = child(root, "tableColumns").into_iter();
        let heads = heads.flat_map(|heads| children(heads, "tableColumn"));
        for (head, (old, new)) in heads.zip(old.columns.iter().zip(&new.columns)) {
            if let Some(name) = head.attribute_node("name").filter(|_| old != new) {
                let new = with_escapes(new).replace('\n', "_x000a_");
                splices.push((name.range_value(), escaped(&new)));
            }
            for formula in head.children().filter(|node| node.is_element()) {
                let text = formula.children().find(|inside| inside.is_text());
                let new = text.and_then(|text| Some((text.range(), all.renamed(text.text()?)?)));
                splices.extend(new.map(|(at, new)| (at, escaped(&new))));
            }
        }
        if new.area != old.area {
            for place in [Some(root), child(root, "autoFilter")]
                .into_iter()
                .flatten()
            {
                if let Some(attribute) = place.attribute_node("ref") {
                    splices.push((attribute.range_value(), new.area.name()));
                }
            }
        }
        if !splices.is_empty() {
            package.put(&old.part, spliced(&text, splices)?);
        }
    }
    Ok(all)
}

/// Rows of a table that something is typed into get the formulas its other rows have. Says
/// which cells.
fn fill_columns(book: &Book, typed: &mut Typed) -> Vec<(usize, Place)> {
    let mut filled = Vec::new();
    for table in &book.tables {
        let (first, last) = table.body();
        let columns = table.area.columns;
        let is_here = |(sheet, at): &(usize, Place)| {
            *sheet == table.sheet && (first..=last).contains(&at.0) && table.area.has(at.0, at.1)
        };
        let asked = typed
            .iter()
            .filter(|(at, says)| is_here(at) && !says.is_empty());
        let rows: BTreeSet<u32> = asked.map(|((_, at), _)| at.0).collect();
        let cells = &book.sheets[table.sheet].1;
        for (at, _) in table
            .is_filled
            .iter()
            .enumerate()
            .filter(|(_, is_filled)| **is_filled)
        {
            let column = columns.0 + at as u32;
            let formula = |row: u32| cells.get(&(row, column))?.formula.as_deref();
            for row in &rows {
                let place = (table.sheet, (*row, column));
                let is_empty = cells
                    .get(&place.1)
                    .is_none_or(|cell| *cell == Content::default());
                if typed.contains_key(&place) || !is_empty {
                    continue;
                }
                let above = (first..*row).rev().take(1000);
                let mut others = above.chain(*row + 1..=last.min(*row + 1000));
                let like = others.find_map(|other| Some((other, formula(other)?)));
                let new = like.and_then(|(other, formula)| {
                    moved(formula, i64::from(*row) - i64::from(other), 0)
                });
                if let Some(new) = new {
                    typed.insert(place, format!("={new}"));
                    filled.push(place);
                }
            }
        }
    }
    filled
}

/// Tells Excel to work out every formula when it opens the file.
fn work_out_again(book: Node, text: &str, splices: &mut Splices) {
    if let Some(look) = child(book, "calcPr") {
        if let Some(flag) = look.attribute_node("fullCalcOnLoad") {
            splices.push((flag.range_value(), "1".into()));
        } else {
            let start = look.range().start;
            let end = text[start..].find([' ', '/', '>']).unwrap_or(1) + start;
            splices.push((end..end, " fullCalcOnLoad=\"1\"".into()));
        }
        return;
    }
    let before = [
        "definedNames",
        "externalReferences",
        "functionGroups",
        "sheets",
    ];
    let before = before.iter().find_map(|name| child(book, name));
    if let Some(before) = before {
        let name = &text[before.range().start + 1..];
        let x = name
            .split(before.tag_name().name())
            .next()
            .unwrap_or_default();
        let end = before.range().end;
        splices.push((end..end, format!("<{x}calcPr fullCalcOnLoad=\"1\"/>")));
    }
}

/// Lists sheets that are new, in the workbook and wherever else a part is named.
fn add_sheets(
    package: &mut Package<Cursor<&[u8]>>,
    main: &str,
    book: Node,
    text: &str,
    new: &[Sheet],
    splices: &mut Splices,
) -> Result<(), String> {
    let list = child(book, "sheets").ok_or(INVALID)?;
    let last = children(list, "sheet").last().ok_or(INVALID)?;
    let tag = &text[last.range()];
    let x = tag[1..].split("sheet").next().unwrap_or_default();
    let numbers = children(list, "sheet").filter_map(|sheet| value(sheet, "sheetId"));
    let highest = numbers
        .filter_map(|number| number.parse::<u32>().ok())
        .max();
    let (folder, file) = main.rsplit_once('/').unwrap_or(("", main));
    let links_part = format!("{folder}/_rels/{file}.rels");
    let links = package.part(&links_part)?.ok_or(INVALID)?;
    let types = package.part("[Content_Types].xml")?.ok_or(INVALID)?;
    let (mut own, mut own_links, mut own_types) = (String::new(), String::new(), String::new());
    for (at, sheet) in new.iter().enumerate() {
        let number = highest.unwrap_or(0) as usize + at + 1;
        let id = format!("rushdino{number}");
        own.push_str(&format!(
            "<{x}sheet name=\"{}\" sheetId=\"{number}\" xmlns:r=\"{RELATIONS}\" r:id=\"{id}\"/>",
            escaped(&sheet.name)
        ));
        own_links.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{RELATIONS}/worksheet\" Target=\"/{}\"/>",
            sheet.part
        ));
        own_types.push_str(&format!(
            "<Override PartName=\"/{}\" ContentType=\"{SHEET_TYPE}\"/>",
            sheet.part
        ));
    }
    splices.push((last.range().end..last.range().end, own));
    for (part, text, new) in [
        (links_part.as_str(), links, own_links),
        ("[Content_Types].xml", types, own_types),
    ] {
        let whole = tree(&text).ok_or(INVALID)?;
        let end = whole
            .root_element()
            .last_child()
            .ok_or(INVALID)?
            .range()
            .end;
        let text = spliced(&text, vec![(end..end, new)])?;
        package.put(part, text);
    }
    Ok(())
}

/// Takes a part out of the file, and out of the lists that name it.
fn drop_part(package: &mut Package<Cursor<&[u8]>>, main: &str, part: &str) -> Result<(), String> {
    let (folder, file) = main.rsplit_once('/').unwrap_or(("", main));
    let end = part.rsplit('/').next().unwrap_or(part);
    for list in [
        format!("{folder}/_rels/{file}.rels"),
        "[Content_Types].xml".to_owned(),
    ] {
        let text = package.optional(&list)?;
        let Some(whole) = tree(&text) else { continue };
        let names = whole.root_element().children().filter(|entry| {
            let name = value(*entry, "Target").or(value(*entry, "PartName"));
            name.is_some_and(|name| name.rsplit('/').next() == Some(end))
        });
        let splices = names.map(|entry| (entry.range(), String::new())).collect();
        package.put(&list, spliced(&text, splices)?);
    }
    package.remove(part);
    Ok(())
}
#[cfg(test)]
mod tests;
