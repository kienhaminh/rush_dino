//! The functions that give as many values as they find, such as `FILTER`, `SORT` and `UNIQUE`,
//! and those that work something out for each of many.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::order::Key;
use super::super::place::MOST_ROWS;
use super::*;

pub(super) const MANY: &[(&str, Many)] = &[
    ("BYCOL", |w, a| by_line(w, a, true)),
    ("BYROW", |w, a| by_line(w, a, false)),
    ("CHOOSECOLS", |w, a| chosen_lines(w, a, true)),
    ("CHOOSEROWS", |w, a| chosen_lines(w, a, false)),
    ("COLUMN", |w, a| numbered(w, a, true)),
    ("DROP", |w, a| {
        let grid = w.grid(a, 0)?;
        let (height, width) = grid.size();
        let (rows, cols) = (left(w, a, 1, height)?, left(w, a, 2, width)?);
        Ok(part(w, &grid, rows, cols)?.part_of(&grid))
    }),
    ("EXPAND", |w, a| {
        let grid = w.grid(a, 0)?;
        let (height, width) = grid.size();
        let size = (size(w, a, 1, height)?, size(w, a, 2, width)?);
        if size.0 < height || size.1 < width {
            return Err(Fault::Value);
        }
        let other = filler(w, a, 3);
        Spread::of(size, |row, col| {
            if row < height && col < width {
                grid.at(w, row, col).clone()
            } else {
                other.clone()
            }
        })
    }),
    ("FILTER", |w, a| {
        let (grid, wanted) = (w.grid(a, 0)?, w.grid(a, 1)?);
        let (height, width) = grid.size();
        let by_row = match wanted.size() {
            (rows, 1) if rows == height => true,
            (1, cols) if cols == width => false,
            _ => return Err(Fault::Value),
        };
        let mut kept = Vec::new();
        for (ix, value) in wanted.values(w).enumerate() {
            if value.as_bool()? {
                kept.push(ix);
            }
        }
        if kept.is_empty() {
            return a.get(2).map(|expr| w.many(expr)).ok_or(Fault::Empty);
        }
        if by_row {
            part(w, &grid, kept, 0..width)
        } else {
            part(w, &grid, 0..height, kept)
        }
    }),
    ("FREQUENCY", |w, a| {
        let (all, ends) = a.split_at(1.min(a.len()));
        let (all, mut ends) = (numbers(w, all)?, numbers(w, ends)?);
        ends.sort_by(|a, b| a.value.total_cmp(&b.value));
        let mut counts = vec![0; ends.len() + 1];
        for one in all {
            counts[ends.partition_point(|end| end.value < one.value)] += 1;
        }
        Spread::of((counts.len(), 1), |row, _| whole(counts[row]))
    }),
    ("HSTACK", |w, a| stacked(w, a, true)),
    ("INDEX", |w, a| {
        let grid = w.grid(a, 0)?;
        let (height, width) = grid.size();
        let at = |ix: usize| match a.get(ix) {
            Some(expr) => w.many(expr),
            None => Spread::one(Value::Nothing),
        };
        let (mut rows, mut cols) = (at(1), at(2));
        if a.len() == 2 && height == 1 {
            // In one row the only number says how far along it.
            (rows, cols) = (Spread::one(Value::number(1.0)), rows);
        } else if a.len() == 2 && width == 1 {
            cols = Spread::one(Value::number(1.0));
        }
        let one = |at: &Value, most: usize| match at.as_number()?.value {
            at if at < 0.0 => Err(Fault::Value),
            at if at as usize > most => Err(Fault::Reference),
            at => Ok(at as usize),
        };
        if rows.is_one() && cols.is_one() {
            let (row, col) = (one(rows.at(0, 0), height)?, one(cols.at(0, 0), width)?);
            let all = |at: usize, size: usize| if at == 0 { 0..size } else { at - 1..at };
            return Ok(part(w, &grid, all(row, height), all(col, width))?.part_of(&grid));
        }
        let size = (rows.size.0.max(cols.size.0), rows.size.1.max(cols.size.1));
        Spread::of(size, |row, col| {
            let at = one(rows.at(row, col), height)
                .and_then(|at_row| Ok((at_row, one(cols.at(row, col), width)?)));
            match at {
                Ok((0, _) | (_, 0)) => Value::Fault(Fault::Value),
                Ok((row, col)) => grid.at(w, row - 1, col - 1).clone(),
                Err(fault) => Value::Fault(fault),
            }
        })
    }),
    ("MAKEARRAY", |w, a| {
        let size = (count(w, a, 0)?, count(w, a, 1)?);
        let make = argument(a, 2)?;
        Spread::of(size, |row, col| {
            let at = [row, col].map(|at| Expr::Number((at + 1) as f64));
            w.applied(make, at.into()).only()
        })
    }),
    ("MAP", |w, a| {
        let (make, lists) = a.split_last().ok_or(Fault::Missing)?;
        let lists: Vec<_> = lists.iter().map(|list| w.many(list)).collect();
        let size = lists.iter().fold((0, 0), |size, list| {
            (size.0.max(list.size.0), size.1.max(list.size.1))
        });
        Spread::of(size, |row, col| {
            let each = lists.iter().map(|list| list.get(row, col).cloned());
            let each = each.map(|value| Expr::Value(value.unwrap_or(Value::Fault(Fault::Missing))));
            w.applied(make, each.collect()).only()
        })
    }),
    ("MMULT", |w, a| {
        let (left, right) = (w.grid(a, 0)?, w.grid(a, 1)?);
        let ((height, along), (other, width)) = (left.size(), right.size());
        if along != other {
            return Err(Fault::Value);
        }
        let number = |grid: &Grid, row, col| match grid.at(w, row, col) {
            Value::Number(number) => Ok(number.value),
            Value::Fault(fault) => Err(*fault),
            _ => Err(Fault::Value),
        };
        Spread::of((height, width), |row, col| {
            let products =
                (0..along).map(|at| Ok(number(&left, row, at)? * number(&right, at, col)?));
            products
                .sum::<Result<f64, Fault>>()
                .map(Value::number)
                .into()
        })
    }),
    ("REDUCE", |w, a| {
        folded(w, a).map(|mut all| all.pop())?.ok_or(Fault::Empty)
    }),
    ("ROW", |w, a| numbered(w, a, false)),
    ("SCAN", |w, a| {
        let size = w.grid(a, 1)?.size();
        let all: Vec<_> = folded(w, a)?.into_iter().map(Spread::only).collect();
        Spread::of(size, |row, col| all[row * size.1 + col].clone())
    }),
    ("SEQUENCE", |w, a| {
        let size = (size(w, a, 0, 1)?, size(w, a, 1, 1)?);
        let part = |ix: usize| match a.get(ix) {
            None | Some(Expr::Nothing) => Ok(Number {
                value: 1.0,
                look: Look::default(),
            }),
            Some(expr) => w.value(expr).as_number(),
        };
        let (start, step) = (part(2)?, part(3)?);
        let look = start.look.beside(&step.look);
        Spread::of(size, |row, col| {
            let at = (row * size.1 + col) as f64;
            Value::like(start.value + step.value * at, look.clone())
        })
    }),
    ("SORT", |w, a| {
        let grid = w.grid(a, 0)?;
        let by_col = matches!(a.get(3), Some(expr) if w.value(expr).as_bool()?);
        let (height, width) = grid.size();
        let (lines, along) = if by_col {
            (width, height)
        } else {
            (height, width)
        };
        let list = |ix: usize| match a.get(ix) {
            None | Some(Expr::Nothing) => vec![Value::number(1.0)],
            Some(expr) => w.many(expr).values,
        };
        let (by, ways) = (list(1), list(2));
        let mut keys = Vec::new();
        for (ix, by) in by.iter().enumerate() {
            let at = by.as_number()?.value;
            if at < 1.0 || at as usize > along {
                return Err(Fault::Value);
            }
            let at = at as usize - 1;
            let down = is_down(ways.get(if ways.len() == 1 { 0 } else { ix }))?;
            let key = |line: usize| match by_col {
                true => Key::of(grid.at(w, at, line).clone()),
                false => Key::of(grid.at(w, line, at).clone()),
            };
            keys.push(((0..lines).map(key).collect(), down));
        }
        in_order(w, &grid, by_col, &keys)
    }),
    ("SORTBY", |w, a| {
        let grid = w.grid(a, 0)?;
        let (height, width) = grid.size();
        let mut keys = Vec::new();
        let mut by_col = None;
        for pair in a.get(1..).unwrap_or_default().chunks(2) {
            let by = w.grid(pair, 0)?;
            let is_across = match by.size() {
                (rows, 1) if rows == height && by_col != Some(true) => false,
                (1, cols) if cols == width && by_col != Some(false) => true,
                _ => return Err(Fault::Value),
            };
            by_col = Some(is_across);
            let way = pair.get(1).filter(|way| **way != Expr::Nothing);
            let down = is_down(way.map(|way| w.value(way)).as_ref())?;
            keys.push((by.values(w).cloned().map(Key::of).collect(), down));
        }
        in_order(w, &grid, by_col.ok_or(Fault::Missing)?, &keys)
    }),
    ("TAKE", |w, a| {
        let grid = w.grid(a, 0)?;
        let (height, width) = grid.size();
        let (rows, cols) = (taken(w, a, 1, height)?, taken(w, a, 2, width)?);
        Ok(part(w, &grid, rows, cols)?.part_of(&grid))
    }),
    ("TEXTSPLIT", |w, a| {
        let text = text(w, a, 0)?;
        let marks = |ix: usize| -> Result<Vec<String>, Fault> {
            match a.get(ix) {
                None | Some(Expr::Nothing) => Ok(Vec::new()),
                Some(expr) => w.many(expr).values.iter().map(Value::as_text).collect(),
            }
        };
        let yes = |ix: usize| a.get(ix).map_or(Ok(false), |expr| w.value(expr).as_bool());
        let (across, down) = (marks(1)?, marks(2)?);
        let (no_empty, any_case) = (yes(3)?, yes(4)?);
        if across.iter().chain(&down).any(String::is_empty) || across.is_empty() && down.is_empty()
        {
            return Err(Fault::Value);
        }
        let split = |text: &str, marks: &[String]| -> Vec<String> {
            let parts = texts::split(text, marks, any_case);
            let parts = parts
                .into_iter()
                .filter(|part| !(no_empty && part.is_empty()));
            parts.map(str::to_owned).collect()
        };
        let rows = split(&text, &down);
        let rows: Vec<_> = rows.iter().map(|row| split(row, &across)).collect();
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let other = filler(w, a, 5);
        Spread::of((rows.len(), width), |row, col| match rows[row].get(col) {
            Some(text) => Value::text(text.as_str()),
            None => other.clone(),
        })
    }),
    ("TOCOL", |w, a| {
        let all = in_line(w, a)?;
        Spread::of((all.len(), 1), |row, _| all[row].clone())
    }),
    ("TOROW", |w, a| {
        let all = in_line(w, a)?;
        Spread::of((1, all.len()), |_, col| all[col].clone())
    }),
    ("TRANSPOSE", |w, a| {
        let grid = w.grid(a, 0)?;
        let (height, width) = grid.size();
        Spread::of((width, height), |row, col| grid.at(w, col, row).clone())
    }),
    ("UNIQUE", |w, a| {
        let grid = w.grid(a, 0)?;
        let yes = |ix: usize| a.get(ix).map_or(Ok(false), |expr| w.value(expr).as_bool());
        let (by_col, once) = (yes(1)?, yes(2)?);
        let (height, width) = grid.size();
        let (lines, along) = if by_col {
            (width, height)
        } else {
            (height, width)
        };
        let mut found: HashMap<Vec<Same>, usize> = HashMap::new();
        let mut kept: Vec<(usize, usize)> = Vec::new();
        for line in 0..lines {
            let values = (0..along).map(|at| match by_col {
                true => Same::of(grid.at(w, at, line)),
                false => Same::of(grid.at(w, line, at)),
            });
            let at = *found.entry(values.collect()).or_insert_with(|| {
                kept.push((line, 0));
                kept.len() - 1
            });
            kept[at].1 += 1;
        }
        let kept = kept.into_iter().filter(|(_, times)| !once || *times == 1);
        let kept: Vec<_> = kept.map(|(line, _)| line).collect();
        lines_of(w, &grid, by_col, kept)
    }),
    ("VSTACK", |w, a| stacked(w, a, false)),
    ("WRAPCOLS", |w, a| wrapped(w, a, true)),
    ("WRAPROWS", |w, a| wrapped(w, a, false)),
    ("XLOOKUP", |w, a| {
        let wanted = w.many(argument(a, 0)?);
        let (keys, results) = (w.grid(a, 1)?, w.grid(a, 2)?);
        let ((down, across), (height, width)) = (keys.size(), results.size());
        let by_col = down == 1 && across > 1;
        let fits = if by_col {
            across == width
        } else {
            across == 1 && down == height
        };
        if !fits {
            return Err(Fault::Value);
        }
        let (how, way) = (lookup_mode(w, a, 4, 0.0)?, lookup_mode(w, a, 5, 1.0)?);
        let found = |wanted: &Value| {
            let keys = looked_through(w, a, 1)?;
            looked_for(w, wanted, &keys, how, way)
        };
        let otherwise = |fault: Fault| match a.get(3) {
            Some(expr) if fault == Fault::Missing && *expr != Expr::Nothing => w.many(expr),
            _ => Spread::one(Value::Fault(fault)),
        };
        if wanted.is_one() {
            return match found(wanted.at(0, 0)) {
                Ok(at) => Ok(lines_of(w, &results, by_col, [at])?.part_of(&results)),
                Err(fault) => Ok(otherwise(fault)),
            };
        }
        // For several it gives the first one of each.
        Spread::of(wanted.size, |row, col| match found(wanted.at(row, col)) {
            Ok(at) if by_col => results.at(w, 0, at).clone(),
            Ok(at) => results.at(w, at, 0).clone(),
            Err(fault) => otherwise(fault).at(0, 0).clone(),
        })
    }),
];

// ---- Parts of them ----

/// Some rows and columns of `grid`.
fn part(
    work: &Work,
    grid: &Grid,
    rows: impl IntoIterator<Item = usize>,
    cols: impl IntoIterator<Item = usize>,
) -> Result<Spread, Fault> {
    let rows: Vec<_> = rows.into_iter().collect();
    let cols: Vec<_> = cols.into_iter().collect();
    Spread::of((rows.len(), cols.len()), |row, col| {
        grid.at(work, rows[row], cols[col]).clone()
    })
}

/// Some rows of `grid`, or columns when `by_col`.
fn lines_of(
    work: &Work,
    grid: &Grid,
    by_col: bool,
    lines: impl IntoIterator<Item = usize>,
) -> Result<Spread, Fault> {
    let (height, width) = grid.size();
    if by_col {
        part(work, grid, 0..height, lines)
    } else {
        part(work, grid, lines, 0..width)
    }
}

/// The number at `ix`, whole. `None` when it is left out.
fn step(work: &Work, arguments: &[Expr], ix: usize) -> Result<Option<i64>, Fault> {
    match arguments.get(ix) {
        None | Some(Expr::Nothing) => Ok(None),
        Some(expr) => Ok(Some(work.value(expr).as_number()?.value.trunc() as i64)),
    }
}

/// How many rows or columns there are to be.
fn size(work: &Work, arguments: &[Expr], ix: usize, usual: usize) -> Result<usize, Fault> {
    match step(work, arguments, ix)? {
        None => Ok(usual),
        Some(count) if count < 0 => Err(Fault::Value),
        Some(count) => Ok(count as usize),
    }
}

/// So many lines of `all` from the start, or from the end when it is less than nothing.
fn taken(
    work: &Work,
    arguments: &[Expr],
    ix: usize,
    all: usize,
) -> Result<std::ops::Range<usize>, Fault> {
    Ok(match step(work, arguments, ix)? {
        None => 0..all,
        Some(count) => {
            let some = (count.unsigned_abs() as usize).min(all);
            if count < 0 { all - some..all } else { 0..some }
        }
    })
}

/// The lines of `all` without so many from the start, or from the end.
fn left(
    work: &Work,
    arguments: &[Expr],
    ix: usize,
    all: usize,
) -> Result<std::ops::Range<usize>, Fault> {
    Ok(match step(work, arguments, ix)? {
        None => 0..all,
        Some(count) => {
            let some = (count.unsigned_abs() as usize).min(all);
            if count < 0 { 0..all - some } else { some..all }
        }
    })
}

/// What stands where there is nothing to put.
fn filler(work: &Work, arguments: &[Expr], ix: usize) -> Value {
    let given = arguments.get(ix).filter(|expr| **expr != Expr::Nothing);
    given.map_or(Value::Fault(Fault::Missing), |expr| work.value(expr))
}

/// The rows or columns by their numbers, counted from the end when they are less than nothing.
fn chosen_lines(work: &Work, arguments: &[Expr], by_col: bool) -> Result<Spread, Fault> {
    let grid = work.grid(arguments, 0)?;
    let all = if by_col { grid.size().1 } else { grid.size().0 };
    let mut lines = Vec::new();
    for argument in &arguments[1..] {
        for value in work.many(argument).values {
            let at = value.as_number()?.value.trunc();
            let line = if at < 0.0 { all as f64 + at } else { at - 1.0 };
            if at == 0.0 || !(0.0..all as f64).contains(&line) {
                return Err(Fault::Value);
            }
            lines.push(line as usize);
        }
    }
    lines_of(work, &grid, by_col, lines)
}

/// The numbers of the rows or columns of some cells, or of the formula's own.
fn numbered(work: &Work, arguments: &[Expr], cols: bool) -> Result<Spread, Fault> {
    let area = match arguments.first() {
        None => Area::between(work.own, work.own),
        Some(Expr::Cells(cells)) => work.meant(cells),
        Some(Expr::Fault(fault)) => return Err(*fault),
        Some(_) => return Err(Fault::Value),
    };
    if cols {
        Spread::of((1, area.width()), |_, col| whole(area.from.col + col + 1))
    } else {
        Spread::of((area.height(), 1), |row, _| whole(area.from.row + row + 1))
    }
}

/// How many rows or columns there are.
pub(super) fn counted(work: &Work, arguments: &[Expr], cols: bool) -> Answer {
    let size = match argument(arguments, 0)? {
        Expr::Cells(Cells::Columns(a, b)) => (MOST_ROWS, a.place.col.abs_diff(b.place.col) + 1),
        _ => work.grid(arguments, 0)?.size(),
    };
    Ok(whole(if cols { size.1 } else { size.0 }))
}

fn stacked(work: &Work, arguments: &[Expr], across: bool) -> Result<Spread, Fault> {
    let parts: Vec<_> = arguments.iter().map(|part| work.many(part)).collect();
    let mut starts = Vec::new();
    let (mut along, mut beside) = (0, 0);
    for part in &parts {
        let (height, width) = part.size;
        starts.push(along);
        along += if across { width } else { height };
        beside = beside.max(if across { height } else { width });
    }
    let size = if across {
        (beside, along)
    } else {
        (along, beside)
    };
    Spread::of(size, |row, col| {
        let (at, other) = if across { (col, row) } else { (row, col) };
        let ix = starts.partition_point(|start| *start <= at) - 1;
        let at = at - starts[ix];
        let value = if across {
            parts[ix].get(other, at)
        } else {
            parts[ix].get(at, other)
        };
        value.cloned().unwrap_or(Value::Fault(Fault::Missing))
    })
}

/// All values one after the other, for `TOCOL` and `TOROW`.
fn in_line(work: &Work, arguments: &[Expr]) -> Result<Vec<Value>, Fault> {
    let grid = work.grid(arguments, 0)?;
    let without = step(work, arguments, 1)?.unwrap_or(0);
    let by_col = matches!(arguments.get(2), Some(expr) if work.value(expr).as_bool()?);
    let (height, width) = grid.size();
    let all: Vec<_> = if by_col {
        let places = (0..width).flat_map(|col| (0..height).map(move |row| (row, col)));
        places.map(|(row, col)| grid.at(work, row, col)).collect()
    } else {
        grid.values(work).collect()
    };
    let is_kept = |value: &&&Value| match value {
        Value::Nothing => without & 1 == 0,
        Value::Fault(_) => without & 2 == 0,
        _ => true,
    };
    let kept: Vec<_> = all
        .iter()
        .filter(is_kept)
        .map(|one| (*one).clone())
        .collect();
    if kept.is_empty() {
        return Err(Fault::Empty);
    }
    Ok(kept)
}

fn wrapped(work: &Work, arguments: &[Expr], by_col: bool) -> Result<Spread, Fault> {
    let grid = work.grid(arguments, 0)?;
    let (height, width) = grid.size();
    let long = count(work, arguments, 1)?;
    if height > 1 && width > 1 {
        return Err(Fault::Value);
    }
    if long == 0 {
        return Err(Fault::Number);
    }
    let all: Vec<_> = grid.values(work).collect();
    let other = filler(work, arguments, 2);
    let lines = all.len().div_ceil(long);
    let long = long.min(all.len());
    let size = if by_col { (long, lines) } else { (lines, long) };
    Spread::of(size, |row, col| {
        let (line, at) = if by_col { (col, row) } else { (row, col) };
        all.get(line * long + at)
            .map_or_else(|| other.clone(), |one| (*one).clone())
    })
}

// ---- Order ----

fn is_down(way: Option<&Value>) -> Result<bool, Fault> {
    match way.map(|way| way.as_number()).transpose()? {
        None => Ok(false),
        Some(way) if way.value == 1.0 => Ok(false),
        Some(way) if way.value == -1.0 => Ok(true),
        Some(_) => Err(Fault::Value),
    }
}

/// The rows of `grid`, or its columns, in the order of `keys`: by the first, and where it is the
/// same by the next one. Each says for every line what it is, and whether it goes down.
fn in_order(
    work: &Work,
    grid: &Grid,
    by_col: bool,
    keys: &[(Vec<Key>, bool)],
) -> Result<Spread, Fault> {
    let (height, width) = grid.size();
    let mut lines: Vec<_> = (0..if by_col { width } else { height }).collect();
    lines.sort_by(|a, b| {
        let mut orders = keys
            .iter()
            .map(|(key, down)| key[*a].against(&key[*b], *down));
        orders
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lines_of(work, grid, by_col, lines)
}

/// What makes two values the same.
#[derive(PartialEq, Eq, Hash)]
enum Same {
    Nothing,
    Number(u64),
    Text(String),
    Bool(bool),
    Fault(Fault),
}

impl Same {
    fn of(value: &Value) -> Self {
        match value {
            Value::Nothing => Self::Nothing,
            // What is lost on the way to a number does not make it another one, nor does -0.
            Value::Number(number) => Self::Number((steady(number.value) + 0.0).to_bits()),
            Value::Text(text) => Self::Text(text.to_lowercase()),
            Value::Bool(value) => Self::Bool(*value),
            Value::Fault(fault) => Self::Fault(*fault),
        }
    }
}

// ---- With a LAMBDA ----

/// What the last argument gives for each row, or each column.
fn by_line(work: &Work, arguments: &[Expr], cols: bool) -> Result<Spread, Fault> {
    let grid = work.grid(arguments, 0)?;
    let make = argument(arguments, 1)?;
    let (height, width) = grid.size();
    let line = |at: usize| -> Result<Expr, Fault> {
        // Cells stay cells, for the functions that take nothing else.
        if let Grid::Cells(area) = &grid {
            let (from, to) = if cols {
                let col = area.from.col + at;
                (Place::new(area.from.row, col), Place::new(area.to.row, col))
            } else {
                let row = area.from.row + at;
                (Place::new(row, area.from.col), Place::new(row, area.to.col))
            };
            return Ok(Expr::Cells(Cells::between(from, to)));
        }
        let line = lines_of(work, &grid, cols, [at])?.part_of(&grid);
        Ok(Expr::Many(Arc::new(line)))
    };
    let each = |at: usize| match line(at) {
        Ok(line) => work.applied(make, vec![line]).only(),
        Err(fault) => Value::Fault(fault),
    };
    if cols {
        Spread::of((1, width), |_, col| each(col))
    } else {
        Spread::of((height, 1), |row, _| each(row))
    }
}

/// What the last argument makes of the first and each value after another, step by step.
fn folded(work: &Work, arguments: &[Expr]) -> Result<Vec<Spread>, Fault> {
    let grid = work.grid(arguments, 1)?;
    let make = argument(arguments, 2)?;
    let mut now = Expr::Many(Arc::new(work.many(&arguments[0])));
    let mut all = Vec::new();
    for value in grid.values(work) {
        let next = work.applied(make, vec![now, Expr::Value(value.clone())]);
        now = if next.is_one() {
            Expr::Value(next.at(0, 0).clone())
        } else {
            Expr::Many(Arc::new(next.clone()))
        };
        all.push(next);
    }
    Ok(all)
}

// ---- Looking something up ----

/// How `XLOOKUP` and `XMATCH` are to look for it.
pub(super) fn lookup_mode(
    work: &Work,
    arguments: &[Expr],
    ix: usize,
    usual: f64,
) -> Result<f64, Fault> {
    let mode = optional(work, arguments, ix, usual)?;
    if (-2.0..=2.0).contains(&mode) {
        Ok(mode)
    } else {
        Err(Fault::Value)
    }
}

/// Where `wanted` is in `grid`: the very value for `how` 0, with `*` and `?` for any letters for
/// 2, and otherwise the next smaller (-1) or larger one (1) when it is not there. A `way` below
/// nothing starts at the end.
pub(super) fn looked_for(
    work: &Work,
    wanted: &Value,
    grid: &Grid,
    how: f64,
    way: f64,
) -> Result<usize, Fault> {
    if let Value::Fault(fault) = wanted {
        return Err(*fault);
    }
    let test = Test::equal(wanted);
    let is_it = |value: &Value| {
        if how == 2.0 {
            return test.holds(value);
        }
        let is_nothing = |value: &Value| *value == Value::Nothing || value.show().is_empty();
        same_kind(value, wanted) && value.compared(wanted).is_eq()
            || is_nothing(value) && is_nothing(wanted)
    };
    let mut near: Option<(usize, &Value)> = None;
    let mut found = None;
    for (ix, value) in grid.values(work).enumerate() {
        if is_it(value) {
            found = Some(ix);
            if way > 0.0 {
                break;
            }
        }
        if how.abs() == 1.0 && same_kind(value, wanted) {
            let is_past = |a: &Value, b: &Value| match how < 0.0 {
                true => a.against(b).is_gt(),
                false => a.against(b).is_lt(),
            };
            let is_nearer = near.is_none_or(|(_, last)| {
                is_past(value, last) || way < 0.0 && value.against(last).is_eq()
            });
            if !is_past(value, wanted) && is_nearer {
                near = Some((ix, value));
            }
        }
    }
    found.or(near.map(|(ix, _)| ix)).ok_or(Fault::Missing)
}
