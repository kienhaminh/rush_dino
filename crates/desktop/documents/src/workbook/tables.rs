//! Tables on a sheet, whose cells a formula names by the words above them.

use std::{
    io::{Read, Seek},
    ops::Range,
};

use roxmltree::Node;

use super::{
    Problem,
    formula::{Area, Token, tokens},
};
use crate::package::{Package, child, children, tree, value};

#[derive(Clone)]
pub(super) struct Table {
    pub part: String,
    pub name: String,
    /// The sheet it is on.
    pub sheet: usize,
    pub area: Area,
    pub has_head: bool,
    pub has_totals: bool,
    pub columns: Vec<String>,
    /// Which of them hold one formula all the way down.
    pub is_filled: Vec<bool>,
}

/// Rows and columns by their name, such as `A1:C9`.
pub(super) fn area(name: &str) -> Option<Area> {
    match tokens(name)?.as_slice() {
        [(Token::Cells(cells), _)] => Some(cells.area()),
        _ => None,
    }
}

/// The tables on a sheet.
pub(super) fn on_sheet<R: Read + Seek>(
    package: &mut Package<R>,
    sheet: usize,
    part: &str,
) -> Result<Vec<Table>, Problem> {
    let mut found = Vec::new();
    let links = package.links(part)?.into_values();
    for link in links.filter(|link| link.kind == "table") {
        let text = package.optional(&link.target)?;
        let table = tree(&text).and_then(|tree| {
            let root = tree.root_element();
            let count = |name: &str| value(root, name).and_then(|count| count.parse::<u32>().ok());
            let columns = children(child(root, "tableColumns")?, "tableColumn");
            let columns: Vec<_> = columns.collect();
            let is_filled = |column: &Node| child(*column, "calculatedColumnFormula").is_some();
            Some(Table {
                part: link.target.clone(),
                name: value(root, "displayName")
                    .or(value(root, "name"))?
                    .to_owned(),
                sheet,
                area: area(value(root, "ref")?)?,
                has_head: count("headerRowCount") != Some(0),
                has_totals: count("totalsRowCount").unwrap_or(0) > 0,
                is_filled: columns.iter().map(is_filled).collect(),
                columns: columns.into_iter().filter_map(called).collect(),
            })
        });
        found.extend(table);
    }
    Ok(found)
}

/// The name of a column, where the end of a line is written `_x000a_`.
fn called(column: Node) -> Option<String> {
    let name = value(column, "name")?;
    Some(super::without_escapes(name).into_owned())
}

impl Table {
    /// The rows between the names and the totals.
    pub(crate) fn body(&self) -> (u32, u32) {
        let (from, to) = self.area.rows;
        (
            from + u32::from(self.has_head),
            to - u32::from(self.has_totals),
        )
    }

    /// The cells that what is in the brackets after the table's name stands for, in a formula
    /// on the row `row`.
    pub(crate) fn cells(&self, inside: &str, row: u32) -> Option<Area> {
        let mut rows = self.body();
        let mut columns: Option<(u32, u32)> = None;
        for (name, _) in parts(inside)? {
            match name.to_lowercase().as_str() {
                "@" | "#this row" => rows = (row, row),
                "#headers" => rows = (self.area.rows.0, self.area.rows.0),
                "#totals" => rows = (self.area.rows.1, self.area.rows.1),
                "#all" => rows = self.area.rows,
                "#data" => rows = self.body(),
                name => {
                    let mut all = self.columns.iter();
                    let at = all.position(|column| column.to_lowercase() == name)?;
                    let at = self.area.columns.0 + at as u32;
                    columns =
                        Some(columns.map_or((at, at), |(from, to)| (from.min(at), to.max(at))));
                }
            }
        }
        Some(Area {
            rows,
            columns: columns.unwrap_or(self.area.columns),
        })
    }
}

/// The names in the brackets after a table's name, and where each is. An `@` is one too.
fn parts(brackets: &str) -> Option<Vec<(String, Range<usize>)>> {
    let end = brackets.strip_prefix('[')?.strip_suffix(']')?.len() + 1;
    let mut found = Vec::new();
    let skipped = |at: usize| {
        let rest = &brackets[at..end];
        at + rest.len() - rest.trim_start().len()
    };
    let mut at = skipped(1);
    if brackets[at..end].starts_with('@') {
        found.push(("@".to_owned(), at..at + 1));
        at = skipped(at + 1);
    }
    if !brackets[at..end].starts_with('[') {
        // One name without brackets of its own.
        let name = brackets[at..end].trim_end();
        if !name.is_empty() {
            found.push((plain(name), at..at + name.len()));
        }
        return Some(found);
    }
    while let Some(open) = brackets[at..end].find('[') {
        let start = at + open + 1;
        let mut letters = brackets[start..end].char_indices();
        let long = loop {
            match letters.next()? {
                (long, ']') => break long,
                (_, '\'') => drop(letters.next()?),
                _ => {}
            }
        };
        found.push((plain(&brackets[start..start + long]), start..start + long));
        at = start + long + 1;
    }
    Some(found)
}

/// A name without the marks before its brackets and hashes.
fn plain(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut letters = name.chars();
    while let Some(letter) = letters.next() {
        out.extend(if letter == '\'' {
            letters.next()
        } else {
            Some(letter)
        });
    }
    out
}

fn marked(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for letter in name.chars() {
        if "[]#'@".contains(letter) {
            out.push('\'');
        }
        out.push(letter);
    }
    out
}

/// The formula with every table and row called as a file has to: `[@Price]` is short for this
/// row of the table `here`. Excel does not open a file that names a column no table has.
pub(super) fn written(
    formula: &str,
    tables: &[Table],
    here: Option<&Table>,
) -> Result<String, String> {
    each(formula, |name, brackets| {
        let known = tables
            .iter()
            .find(|table| table.name.to_lowercase() == name.to_lowercase());
        let table = if name.is_empty() { here } else { known };
        let table = table.ok_or_else(|| {
            let names: Vec<_> = tables.iter().map(|table| table.name.as_str()).collect();
            let names = match names.is_empty() {
                true => "This file has no tables".to_owned(),
                false => format!("The tables here are {}", names.join(", ")),
            };
            format!("{name}{brackets} is no column of a table. {names}")
        })?;
        if table.cells(brackets, 0).is_none() {
            let columns = table.columns.join(", ");
            return Err(format!(
                "{name}{brackets} is no column of the table {}, which has: {columns}",
                table.name
            ));
        }
        let parts = parts(brackets).unwrap_or_default();
        let Some(((_, row), rest)) = parts.split_first().filter(|(first, _)| first.0 == "@") else {
            return Ok(Some(format!("{}{brackets}", table.name)));
        };
        let inside = brackets[row.end..brackets.len() - 1].trim();
        Ok(Some(match (rest.is_empty(), inside.starts_with('[')) {
            (true, _) => format!("{}[#This Row]", table.name),
            (false, true) => format!("{}[[#This Row],{inside}]", table.name),
            (false, false) => format!("{}[[#This Row],[{inside}]]", table.name),
        }))
    })
}

/// The formula after a column of a table got another name.
pub(super) fn renamed(formula: &str, table: &str, old: &str, new: &str) -> Option<String> {
    let (table, old) = (table.to_lowercase(), old.to_lowercase());
    let result = each(formula, |name, brackets| {
        // In a table's own part it may leave out its name.
        if !name.is_empty() && name.to_lowercase() != table {
            return Ok(None);
        }
        let mut out = brackets.to_owned();
        for (part, at) in parts(brackets).unwrap_or_default().into_iter().rev() {
            if part.to_lowercase() == old {
                out.replace_range(at, &marked(new));
            }
        }
        Ok(Some(format!("{name}{out}")))
    });
    result.ok().filter(|new| new != formula)
}

/// Puts something else for each `Table[…]` of a formula.
fn each(
    formula: &str,
    change: impl Fn(&str, &str) -> Result<Option<String>, String>,
) -> Result<String, String> {
    let mut out = String::with_capacity(formula.len());
    let mut reached = 0;
    for (token, at) in tokens(formula).unwrap_or_default() {
        let text = &formula[at.clone()];
        // Another file is in brackets too, and a cell of it follows.
        if token != Token::Elsewhere || !text.ends_with(']') || text.starts_with('\'') {
            continue;
        }
        let (name, brackets) = text.split_at(text.find('[').unwrap_or(0));
        if let Some(new) = change(name, brackets)? {
            out.push_str(&formula[reached..at.start]);
            out.push_str(&new);
            reached = at.end;
        }
    }
    out.push_str(&formula[reached..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_finds_its_cells_by_their_names() {
        let table = Table {
            part: String::new(),
            name: "Chi".into(),
            sheet: 0,
            area: area("B2:D9").unwrap(),
            has_head: true,
            has_totals: true,
            columns: ["Tên", "Giá [đ]", "Tổng"].map(str::to_owned).into(),
            is_filled: vec![false; 3],
        };
        for (inside, cells) in [
            ("[Tổng]", "D3:D8"),
            ("[]", "B3:D8"),
            ("[@Tên]", "B5"),
            ("[[#This Row],[Giá '[đ']]]", "C5"),
            ("[[Tên]:[Tổng]]", "B3:D8"),
            ("[[#Headers],[Tên]]", "B2"),
            ("[[#Totals],[Tổng]]", "D9"),
            ("[#All]", "B2:D9"),
        ] {
            assert_eq!(table.cells(inside, 5), area(cells), "{inside}");
        }
        assert_eq!(table.cells("[Khác]", 5), None);
        let tables = [table];
        let here = Some(&tables[0]);
        for (typed, file) in [
            ("[@Tổng]*2", "Chi[[#This Row],[Tổng]]*2"),
            ("SUM(chi[Tổng],[Tên])", "SUM(Chi[Tổng],Chi[Tên])"),
            (
                "SUM(Chi[@[Tên]:[Tổng]])",
                "SUM(Chi[[#This Row],[Tên]:[Tổng]])",
            ),
            (
                "COUNTA([@])+[1]Khác!A1",
                "COUNTA(Chi[#This Row])+[1]Khác!A1",
            ),
        ] {
            assert_eq!(written(typed, &tables, here).as_deref(), Ok(file));
        }
        assert!(written("[@Tổng]", &tables, None).is_err());
        assert!(written("Chi[Thuế]", &tables, None).is_err());
        let new = renamed(
            "SUM(Chi[[#All],[Tổng]])+Khác[Tổng]",
            "chi",
            "Tổng",
            "Tổng [đ]",
        );
        assert_eq!(
            new.as_deref(),
            Some("SUM(Chi[[#All],[Tổng '[đ']]])+Khác[Tổng]")
        );
    }
}
