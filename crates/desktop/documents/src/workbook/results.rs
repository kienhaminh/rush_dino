//! What the formulas give once cells have changed. Only those that read a changed cell are worked
//! out again, by whoever can: this crate has no functions. What cannot be worked out here is left
//! without a result, which Excel then finds when it opens the file.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use super::{
    formula::{Area, NAMED, Token, tokens, unmarked},
    tables::Table,
};

/// What a cell holds or a formula gives.
#[derive(Debug, Clone, PartialEq)]
pub enum Given {
    Number(f64),
    Text(String),
    Bool(bool),
    /// Such as `#N/A`.
    Fault(String),
}

/// Works out the formulas of a table written as CSV, in which every cell is a formula. Gives what
/// each cell is, by its row and column from 1, or `None` when it takes too long.
pub(crate) type WorkOut<'a> = &'a dyn Fn(&str) -> Option<HashMap<(u32, u32), Given>>;

/// A cell by its row and column.
pub(super) type Place = (u32, u32);

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Content {
    pub value: Option<Given>,
    pub formula: Option<String>,
}

#[derive(Default)]
pub(super) struct Book {
    pub sheets: Vec<(String, BTreeMap<Place, Content>)>,
    /// What names stand for, in small letters; some only on one sheet.
    pub names: HashMap<(Option<usize>, String), String>,
    pub tables: Vec<Table>,
    /// Formulas that fill several cells, by their sheet and first cell.
    pub filled: Vec<(usize, Place, Area)>,
}

/// More rows or cells than this are left to Excel.
const MOST_ROWS: u32 = 200_000;
const MOST_CELLS: usize = 300_000;
/// Names can stand for names.
const MOST_DEEP: usize = 8;
/// Functions that find out themselves which cells they read.
const FINDING: [&str; 2] = ["INDIRECT", "OFFSET"];
/// Functions that give something else each time.
const CHANGING: [&str; 3] = ["NOW(", "TODAY(", "RAND"];

/// Where the columns of each sheet begin when all are one table.
type Offsets = [u32];

/// A formula as it reads here.
#[derive(Default)]
struct Read {
    areas: Vec<(usize, Area)>,
    /// It may read cells that are not known here.
    is_unknown: bool,
}

impl Book {
    fn sheet(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        self.sheets
            .iter()
            .position(|sheet| sheet.0.to_lowercase() == name)
    }

    fn read(&self, sheet: usize, place: Place, formula: &str) -> Read {
        let mut read = Read::default();
        self.written(sheet, place, formula, None, &mut read, 0);
        read
    }

    /// The formula with its cells as they are called in one table of all sheets, or `None` when
    /// it cannot be written so. Notes in `read` which cells those are.
    fn written(
        &self,
        sheet: usize,
        place: Place,
        formula: &str,
        offsets: Option<&Offsets>,
        read: &mut Read,
        depth: usize,
    ) -> Option<String> {
        let is_said = depth < MOST_DEEP && !formula.is_empty();
        let Some(tokens) = tokens(formula).filter(|_| is_said) else {
            read.is_unknown = true;
            return None;
        };
        let mut out = String::new();
        let mut reached = 0;
        let mut is_whole = true;
        for (token, at) in tokens {
            let new = match token {
                Token::Cells(cells) => {
                    let on = match cells.sheet_name() {
                        Some(name) => self.sheet(&name),
                        None => Some(sheet),
                    };
                    match on {
                        Some(on) => {
                            read.areas.push((on, cells.area()));
                            let by = offsets.map_or(0, |offsets| offsets[on]);
                            let is_row = cells.from.column.is_none();
                            cells.moved(0, by.into(), true).filter(|_| !is_row)
                        }
                        None => {
                            // Several sheets at once, such as `Jan:Dec!A1`, or one that is gone.
                            read.is_unknown = true;
                            None
                        }
                    }
                }
                // The names `LET` and `LAMBDA` give.
                Token::Name(name) if name.starts_with(NAMED) => {
                    Some(name.trim_start_matches(NAMED).to_owned())
                }
                Token::Name(name) => {
                    let is_bool = ["true", "false"].contains(&name.to_lowercase().as_str());
                    let whole = self
                        .table(name)
                        .map(|table| (table.sheet, table.cells("[]", 0)));
                    let own = (Some(sheet), name.to_lowercase());
                    let named = self
                        .names
                        .get(&own)
                        .or_else(|| self.names.get(&(None, own.1)));
                    if is_bool {
                        Some(name.to_owned())
                    } else if let Some((on, Some(area))) = whole {
                        read.areas.push((on, area));
                        Some(called(area, offsets.map_or(0, |offsets| offsets[on])))
                    } else if let Some(named) = named {
                        let inside = self.written(sheet, place, named, offsets, read, depth + 1);
                        inside.map(
                            |inside| match named.contains(['+', '-', '*', '/', '&', '=']) {
                                true => format!("({inside})"),
                                false => inside,
                            },
                        )
                    } else {
                        // One that means nothing gives an error whatever changes.
                        None
                    }
                }
                Token::Elsewhere => {
                    let text = &formula[at.clone()];
                    let bracket = text.find('[').unwrap_or(0);
                    // Another file does not change with this one.
                    let is_file = text.starts_with(['[', '\'']);
                    let table = self.table(&text[..bracket]);
                    let area = table.and_then(|table| table.cells(&text[bracket..], place.0));
                    match (table, area) {
                        (Some(table), Some(area)) => {
                            read.areas.push((table.sheet, area));
                            Some(called(
                                area,
                                offsets.map_or(0, |offsets| offsets[table.sheet]),
                            ))
                        }
                        _ => {
                            read.is_unknown |= !is_file;
                            None
                        }
                    }
                }
                Token::Function(name) => {
                    let plain = unmarked(name);
                    read.is_unknown |= FINDING.contains(&plain.to_uppercase().as_str());
                    Some(format!("{plain}("))
                }
                Token::Sign("#" | "@" | ":") => None,
                _ => Some(formula[at.clone()].to_owned()),
            };
            is_whole &= new.is_some();
            out.push_str(&formula[reached..at.start]);
            out.push_str(&new.unwrap_or_default());
            reached = at.end;
        }
        is_whole.then_some(out)
    }

    fn table(&self, name: &str) -> Option<&Table> {
        let name = name.to_lowercase();
        self.tables
            .iter()
            .find(|table| table.name.to_lowercase() == name)
    }

    /// Programs that work nothing out give every formula a nought, which is no result.
    pub(crate) fn forget_noughts(&mut self) {
        let is_nought = |cell: &Content| matches!(cell.value, None | Some(Given::Number(0.0)));
        if self.formulas().all(|(_, cell)| is_nought(cell)) {
            for (_, cells) in &mut self.sheets {
                let formulas = cells.values_mut().filter(|cell| cell.formula.is_some());
                formulas.for_each(|cell| cell.value = None);
            }
        }
    }

    fn formulas(&self) -> impl Iterator<Item = ((usize, Place), &Content)> {
        self.sheets
            .iter()
            .enumerate()
            .flat_map(|(sheet, (_, cells))| {
                let cells = cells.iter().filter(|(_, cell)| cell.formula.is_some());
                cells.map(move |(place, cell)| ((sheet, *place), cell))
            })
    }

    /// The formulas that read any of these cells, or read what reads them.
    fn reading(&self, cells: impl IntoIterator<Item = (usize, Place)>) -> HashSet<(usize, Place)> {
        let mut single: HashMap<(usize, Place), Vec<(usize, Place)>> = HashMap::new();
        let mut wide: Vec<(usize, Area, (usize, Place))> = Vec::new();
        let mut open: VecDeque<_> = cells.into_iter().collect();
        let mut found = HashSet::new();
        for (at, cell) in self.formulas() {
            let read = self.read(at.0, at.1, cell.formula.as_deref().unwrap_or_default());
            if read.is_unknown {
                found.insert(at);
                open.push_back(at);
                continue;
            }
            for (sheet, area) in read.areas {
                if area.rows.0 == area.rows.1 && area.columns.0 == area.columns.1 {
                    let cell = (sheet, (area.rows.0, area.columns.0));
                    single.entry(cell).or_default().push(at);
                } else {
                    wide.push((sheet, area, at));
                }
            }
        }
        while let Some(cell) = open.pop_front() {
            for (sheet, at, area) in &self.filled {
                if (*sheet, *at) == cell {
                    let cells = self.sheets[*sheet]
                        .1
                        .keys()
                        .filter(|at| area.has(at.0, at.1));
                    open.extend(cells.filter(|other| *other != at).map(|at| (*sheet, *at)));
                }
            }
            let mut next = single.remove(&cell).unwrap_or_default();
            wide.retain(|(sheet, area, at)| {
                let reads = *sheet == cell.0 && area.has(cell.1.0, cell.1.1);
                if reads {
                    next.push(*at);
                }
                !reads
            });
            open.extend(next.into_iter().filter(|at| found.insert(*at)));
        }
        found
    }

    /// The book as one table, sheet beside sheet. Of the formulas only `these` are left to work
    /// out; the others are what they gave.
    fn one_table(
        &self,
        these: &HashSet<(usize, Place)>,
        unread: &HashSet<(usize, Place)>,
    ) -> Option<(String, Vec<u32>)> {
        let mut widths: Vec<u32> = Vec::new();
        for (_, cells) in &self.sheets {
            widths.push(cells.keys().map(|place| place.1).max().unwrap_or(0));
        }
        for at in these {
            let cell = self.sheets[at.0].1.get(&at.1)?;
            let read = self.read(at.0, at.1, cell.formula.as_deref()?);
            for (sheet, area) in read.areas {
                // A whole row reaches into the next sheet.
                if area.columns.1 < 16_384 {
                    widths[sheet] = widths[sheet].max(area.columns.1);
                }
            }
        }
        let mut offsets = Vec::new();
        let mut wide = 0;
        for width in widths {
            offsets.push(wide);
            wide += width;
        }
        let count: usize = self.sheets.iter().map(|(_, cells)| cells.len()).sum();
        let rows = self
            .sheets
            .iter()
            .filter_map(|(_, cells)| cells.keys().next_back());
        let rows = rows.map(|place| place.0).max().unwrap_or(0);
        if wide > 18_278 || rows > MOST_ROWS || count > MOST_CELLS {
            return None;
        }
        let mut lines: Vec<Vec<(u32, String)>> = vec![Vec::new(); rows as usize];
        for (sheet, (_, cells)) in self.sheets.iter().enumerate() {
            for (place, cell) in cells {
                let at = (sheet, *place);
                let formula = cell.formula.as_deref().filter(|_| these.contains(&at));
                let says = match (formula, &cell.value) {
                    (Some(formula), _) => {
                        let mut read = Read::default();
                        let written =
                            self.written(sheet, *place, formula, Some(&offsets), &mut read, 0);
                        written
                            .filter(|_| !unread.contains(&at))
                            .unwrap_or("NOT_KNOWN".into())
                    }
                    (None, Some(Given::Number(number))) => format!("{number}"),
                    (None, Some(Given::Bool(yes))) => if *yes { "TRUE" } else { "FALSE" }.into(),
                    (None, Some(Given::Text(text))) => {
                        format!("\"{}\"", text.replace('"', "\"\""))
                    }
                    (None, Some(Given::Fault(fault))) => fault.clone(),
                    (None, None) => continue,
                };
                let quoted = format!("\"={}\"", says.replace('"', "\"\""));
                lines[place.0 as usize - 1].push((offsets[sheet] + place.1, quoted));
            }
        }
        let mut out = String::new();
        for cells in lines {
            let mut reached = 1;
            for (column, cell) in cells {
                out.extend(std::iter::repeat_n(',', (column - reached) as usize));
                out.push_str(&cell);
                reached = column;
            }
            out.push_str(if reached == 1 { ",\n" } else { "\n" });
        }
        Some((out, offsets))
    }
}

fn called(area: Area, by: u32) -> String {
    use super::formulas::letters;
    let (rows, columns) = (area.rows, area.columns);
    let (from, to) = (letters(columns.0 + by), letters(columns.1 + by));
    if rows.0 == rows.1 && from == to {
        return format!("{from}{}", rows.0);
    }
    format!("{from}{}:{to}{}", rows.0, rows.1)
}

/// What every formula gives that has to be worked out again, `None` where that is left to Excel.
/// `before` is the book as it was, with which whoever works it out shows that it can.
pub(super) fn after(
    before: &Book,
    book: &Book,
    changed: &[(usize, Place)],
    work_out: WorkOut,
) -> BTreeMap<(usize, Place), Option<Given>> {
    // Those without a result yet are worked out with them.
    let waiting = book.formulas().filter(|(_, cell)| cell.value.is_none());
    let waiting: Vec<_> = waiting.map(|(at, _)| at).collect();
    let mut these = book.reading(changed.iter().chain(&waiting).copied());
    these.extend(waiting);
    these.extend(changed.iter().filter(|at| {
        let cell = book.sheets[at.0].1.get(&at.1);
        cell.is_some_and(|cell| cell.formula.is_some())
    }));
    if these.is_empty() {
        return BTreeMap::new();
    }
    let run = |book: &Book, these: &HashSet<_>, unread: &HashSet<_>| {
        let (table, offsets) = book.one_table(these, unread)?;
        let given = work_out(&table)?;
        Some(move |(sheet, place): (usize, Place)| -> Option<Given> {
            let given = given.get(&(place.0, place.1 + offsets[sheet]))?;
            let is_known = !matches!(given, Given::Fault(fault) if !super::formula::is_fault(fault)
                || fault == "#NAME?");
            is_known.then(|| given.clone())
        })
    };
    // What reads a formula without a result has one that may be old.
    let waiting = before.formulas().filter(|(_, cell)| cell.value.is_none());
    let old = before.reading(waiting.map(|(at, _)| at));
    let known = |at: &(usize, Place)| {
        let cell = before.sheets.get(at.0)?.1.get(&at.1)?;
        let same = book.sheets[at.0].1.get(&at.1)?.formula == cell.formula;
        cell.value
            .as_ref()
            .filter(|_| same && cell.formula.is_some() && !old.contains(at))
    };
    let had: HashSet<_> = these
        .iter()
        .copied()
        .filter(|at| known(at).is_some())
        .collect();
    // Only Excel lays out what fills several cells.
    let filled = book.filled.iter().filter(|(_, _, area)| !area.is_one());
    let filled = filled.map(|(sheet, at, _)| (*sheet, *at));
    let mut unread: HashSet<_> = filled.filter(|at| these.contains(at)).collect();
    if !had.is_empty() {
        let given = run(before, &had, &HashSet::new());
        // What depends on the time gave something else then.
        let timed = before.formulas().filter(|(_, cell)| {
            let formula = cell.formula.as_deref().unwrap_or_default().to_uppercase();
            CHANGING.iter().any(|name| formula.contains(name))
        });
        let timed: Vec<_> = timed.map(|(at, _)| at).collect();
        let mut may_differ = before.reading(timed.iter().copied());
        may_differ.extend(timed);
        for at in &had {
            let given = given.as_ref().and_then(|given| given(*at));
            let is_right = |given| may_differ.contains(at) || is_same(&given, known(at));
            if !given.is_some_and(is_right) {
                unread.insert(*at);
            }
        }
    }
    let after_them = book.reading(unread.iter().copied());
    unread.extend(after_them.intersection(&these));
    let given = run(book, &these, &unread);
    let results = these.into_iter().map(|at| {
        let result = given.as_ref().filter(|_| !unread.contains(&at));
        (at, result.and_then(|given| given(at)))
    });
    let mut results: BTreeMap<_, _> = results.collect();
    // What reads one without a result cannot have one either.
    let without = results.iter().filter(|(_, given)| given.is_none());
    let without: Vec<_> = without.map(|(at, _)| *at).collect();
    for at in book.reading(without) {
        results.insert(at, None);
    }
    results
}

fn is_same(given: &Given, known: Option<&Given>) -> bool {
    match (given, known) {
        (Given::Number(a), Some(Given::Number(b))) => {
            (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
        }
        (given, known) => Some(given) == known,
    }
}
