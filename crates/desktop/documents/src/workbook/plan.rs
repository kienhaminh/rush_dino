//! What a bot asks for: values for cells, and rows and columns to add or to delete.

use std::collections::{BTreeMap, HashSet};

use super::{
    Sheet,
    formula::{Area, MOST_COLUMNS, MOST_ROWS, Token, moved, tokens},
    results::Place,
    shift::{Line, Move, Shift},
};

/// The most letters a cell holds.
const MOST_LETTERS: usize = 32_767;
const MOST_CELLS: u64 = 20_000;
const MOST_LINES: u32 = 10_000;

/// What to type into the cells of each sheet, by the sheet's place.
pub(super) type Typed = BTreeMap<(usize, Place), String>;

#[derive(Default)]
pub(super) struct Plan<'a> {
    cells: Vec<Ask<'a>>,
    lines: Vec<Ask<'a>>,
}

struct Ask<'a> {
    key: &'a str,
    sheet: Option<String>,
    area: Area,
    says: &'a str,
}

impl<'a> Plan<'a> {
    pub(crate) fn new(changes: &'a [(String, String)]) -> Result<Self, String> {
        let mut plan = Self::default();
        for (key, says) in changes {
            let (sheet, cells) = match key.rsplit_once('!') {
                Some((sheet, cells)) => (Some(sheet.trim()), cells.trim()),
                None => (None, key.trim()),
            };
            let sheet = sheet.map(|name| {
                let inside = name
                    .strip_prefix('\'')
                    .and_then(|name| name.strip_suffix('\''));
                inside.map_or_else(|| name.to_owned(), |name| name.replace("''", "'"))
            });
            let named = tokens(cells).and_then(|tokens| match tokens.as_slice() {
                [(Token::Cells(cells), _)] => Some(cells.area()),
                _ => None,
            });
            let area = named.ok_or_else(|| {
                format!(
                    "\"{key}\" names no cells: write them like B2, B2:B9 or Sheet1!B2, whole \
                     rows like 5:6 and whole columns like C:C"
                )
            })?;
            let is_whole = area.rows == (1, MOST_ROWS) || area.columns == (1, MOST_COLUMNS);
            let ask = Ask {
                key,
                sheet,
                area,
                says,
            };
            if is_whole {
                plan.lines.push(ask);
            } else {
                plan.cells.push(ask);
            }
        }
        if plan.cells.is_empty() && plan.lines.is_empty() {
            return Err("Name at least one cell to change".into());
        }
        Ok(plan)
    }

    pub(crate) fn has_lines(&self) -> bool {
        !self.lines.is_empty()
    }

    /// The rows and columns that come and go.
    pub(crate) fn shifts(&self, sheets: &[Sheet]) -> Result<Vec<Shift>, String> {
        let mut shifts: Vec<Shift> = Vec::new();
        for ask in &self.lines {
            let sheet = match (ask.on(sheets)?, &ask.sheet) {
                (Some(sheet), _) => sheet,
                (None, name) => {
                    let name = name.as_deref().unwrap_or_default();
                    return Err(format!("There is no sheet \"{name}\""));
                }
            };
            let is_new = match ask.says.trim().to_lowercase().as_str() {
                "insert" => true,
                "delete" => false,
                _ => {
                    return Err(format!(
                        "{} are whole rows or columns, which take \"insert\" or \"delete\"",
                        ask.key
                    ));
                }
            };
            let is_rows = ask.area.columns == (1, MOST_COLUMNS);
            let (first, last) = if is_rows {
                ask.area.rows
            } else {
                ask.area.columns
            };
            let count = last - first + 1;
            if count > MOST_LINES {
                return Err(format!("{} is more than {MOST_LINES} at once", ask.key));
            }
            let at = shifts.iter().position(|shift| shift.sheet == sheet);
            let at = at.unwrap_or_else(|| {
                shifts.push(Shift {
                    sheet,
                    name: sheets[sheet].name.clone(),
                    rows: Line::default(),
                    columns: Line::default(),
                });
                shifts.len() - 1
            });
            let shift = &mut shifts[at];
            let line = if is_rows {
                &mut shift.rows
            } else {
                &mut shift.columns
            };
            let mut others = line.0.iter().filter(|other| other.is_new == is_new);
            let is_twice = others.any(|other| match is_new {
                true => other.first == first,
                false => other.first <= last && first < other.first + other.count,
            });
            if is_twice {
                return Err(format!("{} is given twice", ask.key));
            }
            line.0.push(Move {
                first,
                count,
                is_new,
            });
        }
        Ok(shifts)
    }

    /// What goes into each cell. Adds the sheets that are not there to `sheets`.
    pub(crate) fn typed(&self, sheets: &mut Vec<Sheet>) -> Result<Typed, String> {
        let mut typed = Typed::new();
        let size = |ask: &Ask| {
            let long = |(from, to): (u32, u32)| u64::from(to - from + 1);
            long(ask.area.rows) * long(ask.area.columns)
        };
        if self.cells.iter().map(size).sum::<u64>() > MOST_CELLS {
            return Err(format!("Change {MOST_CELLS} cells at once at most"));
        }
        for ask in &self.cells {
            let sheet = match (ask.on(sheets)?, &ask.sheet) {
                (Some(sheet), _) => sheet,
                (None, name) => {
                    let name = name.clone().unwrap_or_default();
                    sheets.push(new_sheet(name, sheets)?);
                    sheets.len() - 1
                }
            };
            if ask.says.chars().count() > MOST_LETTERS {
                let key = ask.key;
                return Err(format!(
                    "{key} is longer than the {MOST_LETTERS} letters a cell can hold"
                ));
            }
            for row in ask.area.rows.0..=ask.area.rows.1 {
                for column in ask.area.columns.0..=ask.area.columns.1 {
                    let (down, right) = (row - ask.area.rows.0, column - ask.area.columns.0);
                    // A formula goes along as when it is dragged over the cells.
                    let formula = ask.says.strip_prefix('=').filter(|_| down + right > 0);
                    let formula = formula.and_then(|own| moved(own, down.into(), right.into()));
                    let says = match formula {
                        Some(formula) => format!("={formula}"),
                        None => ask.says.to_owned(),
                    };
                    if typed.insert((sheet, (row, column)), says).is_some() {
                        return Err(format!("{} is given twice", ask.key));
                    }
                }
            }
        }
        Ok(typed)
    }
}

impl Ask<'_> {
    /// The sheet that is meant, or `None` when there is none by that name.
    fn on(&self, sheets: &[Sheet]) -> Result<Option<usize>, String> {
        let Some(name) = &self.sheet else {
            if sheets.len() == 1 {
                return Ok(Some(0));
            }
            let names = sheets
                .iter()
                .map(|sheet| format!("{}!{}", sheet.name, self.key));
            let names = names.collect::<Vec<_>>().join(", ");
            return Err(format!("Say which sheet {} is on: {names}", self.key));
        };
        let exact = sheets.iter().position(|sheet| sheet.name == *name);
        let name = name.to_lowercase();
        let close = || {
            sheets
                .iter()
                .position(|sheet| sheet.name.to_lowercase() == name)
        };
        Ok(exact.or_else(close))
    }
}

fn new_sheet(name: String, sheets: &[Sheet]) -> Result<Sheet, String> {
    let odd = |letter: char| "[]:*?/\\".contains(letter) || letter.is_control();
    let is_quoted = name.starts_with('\'') || name.ends_with('\'');
    if name.is_empty() || name.chars().count() > 31 || name.contains(odd) || is_quoted {
        return Err(format!(
            "There is no sheet \"{name}\", and a new one cannot be called that: at most 31 \
             letters, without [ ] : * ? / \\"
        ));
    }
    let taken: HashSet<_> = sheets.iter().map(|sheet| sheet.part.as_str()).collect();
    let parts = (sheets.len() + 1..).map(|number| format!("xl/worksheets/sheet{number}.xml"));
    let part = parts
        .into_iter()
        .find(|part| !taken.contains(part.as_str()));
    Ok(Sheet {
        name,
        part: part.unwrap_or_default(),
        hidden: false,
    })
}
