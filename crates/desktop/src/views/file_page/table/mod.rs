//! A table of My Space: the cells of a CSV file, written where they stand. What starts with `=` is
//! worked out as in every spreadsheet, and saved as it was typed.

mod grid;
mod keys;
mod layout;
#[cfg(all(test, feature = "visual-snapshot"))]
mod tests;
mod tools;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, Pixels, ScrollHandle,
    SharedString, Size, Subscription, Window, point, px,
};
use gpui_component::input::TextareaState;

use super::FilePage;
use crate::models::cursors::{Change, ChangeVerb};
use crate::models::sheet::{
    Area, Block, Place, READ_AT_MOST, Results, Sheet, Summary, Value, formula, number::Habits,
};
use crate::theme::DOCK_CLEARANCE;
use crate::views::composer::Picked;
use layout::{Layout, Lines, ROW};

/// How many edits can be undone.
const UNDO: usize = 200;
/// How many cells formulas may read while the page waits for them, and for how long; past that
/// they are worked out behind it.
const READ_AT_ONCE: usize = 300_000;
const SLOW: Duration = Duration::from_millis(30);
/// How many they may read before the file is on screen.
const READ_AHEAD: usize = 10_000_000;
/// The width of a column with nothing in it.
const EMPTY_WIDTH: f32 = 96.0;
const LEAST_WIDTH: f32 = 48.0;
/// Rows to write in past the last one.
const SPARE_ROWS: usize = 20;
/// The lines a cell shows of a text being written before it scrolls.
const LINES_WRITTEN: usize = 12;

/// A table and what its formulas give.
#[derive(Clone)]
pub(super) struct Held {
    text: SharedString,
    sheet: Sheet,
    results: Arc<Results>,
    /// How each column writes its numbers.
    habits: Vec<Habits>,
    /// The first row looks like it names the columns.
    named: bool,
}

impl Held {
    fn read(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        let sheet = Sheet::read(&text);
        let habits: Vec<_> = (0..sheet.width()).map(|col| sheet.habits(col)).collect();
        Self {
            named: sheet.has_header_by(&habits),
            habits,
            results: Arc::default(),
            text,
            sheet,
        }
    }

    /// The table in `text`, a file or its start, with its formulas worked out if that takes no
    /// longer than a moment. It takes a while when the file is large, so not on the page.
    pub fn open(text: &str, partial: bool) -> Self {
        // The last row of a start may be cut off.
        let end = partial.then(|| text.rfind('\n')).flatten();
        let mut held = Self::read(text[..end.unwrap_or(text.len())].to_owned());
        if let Some(results) = held.sheet.calculate(now(), READ_AHEAD) {
            held.results = Arc::new(results);
        }
        held
    }

    /// The table after a change to some cells, or to where they are.
    fn changed(&self, sheet: Sheet, moves: Moves) -> Self {
        let text = sheet.write();
        if moves == Moves::Cells {
            return Self::read(text);
        }
        let mut habits = self.habits.clone();
        habits.resize(sheet.width(), Habits::default());
        for col in sheet.changed(&self.sheet).iter().flat_map(Area::cols) {
            if let Some(habits) = habits.get_mut(col) {
                *habits = sheet.habits(col);
            }
        }
        Self {
            named: sheet.has_header_by(&habits),
            habits,
            // What stood there stays until the new results are in.
            results: self.results.clone(),
            text: text.into(),
            sheet,
        }
    }

    fn value(&self, place: Place) -> Value {
        let habits = self.habits.get(place.col).copied().unwrap_or_default();
        self.sheet.value(place, &self.results, habits)
    }

    /// What stands in the cell at `place`, also when a formula elsewhere fills it.
    fn shown(&self, place: Place) -> Cow<'_, str> {
        let cell = self.sheet.cell(place);
        if !cell.is_empty() && !formula::is_formula(cell) {
            return cell.into();
        }
        match self.results.get(place) {
            Some(value) => value.show().into(),
            None if cell.is_empty() => cell.into(),
            // It is not in yet.
            None => "…".into(),
        }
    }

    /// Nothing stands in the cell at `place`.
    fn is_empty(&self, place: Place) -> bool {
        let is_filled = || {
            self.results
                .get(place)
                .is_some_and(|value| *value != Value::Nothing)
        };
        self.sheet.cell(place).is_empty() && !is_filled()
    }

    /// How many rows and columns there are, with those formulas fill past the last one.
    fn size(&self) -> (usize, usize) {
        self.results.size(&self.sheet)
    }

    /// The whole table, if it has a cell.
    fn area(&self) -> Option<Area> {
        let (rows, cols) = self.size();
        let last = Place::new(rows.checked_sub(1)?, cols.checked_sub(1)?);
        Some(Area::between(Place::default(), last))
    }

    /// The part of `area` that is in the table.
    fn within(&self, area: Area) -> Option<Area> {
        let last = self.area()?.to;
        let to = Place::new(area.to.row.min(last.row), area.to.col.min(last.col));
        (area.from.row <= to.row && area.from.col <= to.col).then_some(Area { to, ..area })
    }

    /// The column stays as it is when the rows are sorted, so they cannot be sorted by it.
    fn is_still(&self, col: usize, names: bool) -> bool {
        self.sheet.still(&self.results, names).contains(&col)
    }
}

fn now() -> chrono::NaiveDateTime {
    chrono::Local::now().naive_local()
}

/// What a click on the numbers or the letters picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Whole {
    #[default]
    No,
    Rows,
    Cols,
}

/// The cells the user has picked, between two corners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Selection {
    /// The one that is written in.
    cell: Place,
    from: Place,
    /// The corner that moves.
    to: Place,
    whole: Whole,
}

impl Selection {
    fn one(cell: Place) -> Self {
        Self::of(cell, cell)
    }

    fn of(from: Place, to: Place) -> Self {
        Self {
            cell: from,
            from,
            to,
            whole: Whole::No,
        }
    }

    fn area(&self) -> Area {
        Area::between(self.from, self.to)
    }
}

/// A cell being written in.
#[derive(Debug, Clone, PartialEq)]
struct Typing {
    place: Place,
    /// It was opened to change what is there, so arrows move within its text.
    opened: bool,
    /// The cells a click put into the formula last, and where in it they are named.
    pointed: Option<(Place, std::ops::Range<usize>)>,
}

/// The rows with one thing in one column.
#[derive(Debug, Clone, PartialEq)]
struct Only {
    col: usize,
    shown: String,
    rows: Rc<Vec<usize>>,
}

struct Step {
    sheet: Sheet,
    selection: Selection,
}

/// What a drag changes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    Cells,
    /// The cells named in the formula being written.
    Named,
    /// The width of a column, from where the pointer took hold of it.
    Width {
        col: usize,
        from: f32,
        width: f32,
    },
}

pub(super) struct TableState {
    now: Held,
    /// An earlier version on screen in its place.
    earlier: Option<Held>,
    /// The text of the file is on screen instead.
    pub source: bool,
    /// The user's word on whether the first row names the columns.
    named: Option<bool>,
    selection: Selection,
    /// The user picked these cells, rather than finding the first one picked.
    picked: bool,
    /// The column where the row being filled with Tab began.
    row_began: Option<usize>,
    typing: Option<Typing>,
    /// Takes every key while the table has the focus, so a text can start in any cell and in any
    /// script. Empty while no cell is being written in.
    field: Entity<TextareaState>,
    /// The field still holds what was taken from it.
    spent: bool,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// How wide each column's cells are, and the widths the user gave some.
    fitted: Vec<f32>,
    given: HashMap<usize, f32>,
    /// The cells changed since they were measured; the second says that columns may only grow.
    unfit: Option<bool>,
    only: Option<Only>,
    find: Option<tools::Find>,
    summed: RefCell<Option<(tools::Summed, Summary)>>,
    pub(super) scroll: ScrollHandle,
    /// The window's own size, more than the table ever has.
    room: Size<Pixels>,
    drag: Option<Drag>,
    /// The formulas take too long for the page to wait for them.
    slow: bool,
    /// There are more formulas than can be worked out.
    too_much: bool,
}

impl TableState {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, LINES_WRITTEN));
        Self {
            now: Held::read(""),
            earlier: None,
            source: false,
            named: None,
            selection: Selection::default(),
            picked: false,
            row_began: None,
            typing: None,
            field,
            spent: false,
            undo: Vec::new(),
            redo: Vec::new(),
            fitted: Vec::new(),
            given: HashMap::new(),
            unfit: Some(false),
            only: None,
            find: None,
            summed: RefCell::default(),
            scroll: ScrollHandle::new(),
            room: window.viewport_size(),
            drag: None,
            slow: false,
            too_much: false,
        }
    }

    pub fn subscribe(&self, cx: &mut Context<FilePage>) -> Subscription {
        cx.observe(&self.field, |this, _, cx| this.table_typed(cx))
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.read(cx).focus_handle(cx)
    }

    /// The text of the file, without what is being written in a cell.
    pub fn text(&self) -> SharedString {
        self.now.text.clone()
    }

    /// A cell holds something it did not before.
    pub fn is_typing(&self, cx: &App) -> bool {
        self.typing.as_ref().is_some_and(|typing| {
            self.field.read(cx).value().as_ref() != self.now.sheet.cell(typing.place)
        })
    }

    fn held(&self) -> &Held {
        self.earlier.as_ref().unwrap_or(&self.now)
    }

    /// The first row names the columns.
    fn has_names(&self) -> bool {
        self.named.unwrap_or(self.held().named)
    }

    /// What the column at `col` is called.
    fn name_of(&self, col: usize) -> String {
        let name = match self.has_names() {
            true => self.held().shown(Place::new(0, col)),
            false => "".into(),
        };
        if name.trim().is_empty() {
            format!("column {}", crate::models::sheet::place::column_name(col))
        } else {
            name.into_owned()
        }
    }

    /// Takes the file as it is now. What was done to it before can't be undone in it.
    pub fn load(&mut self, held: Held) {
        self.now = held;
        self.slow = false;
        self.undo.clear();
        self.redo.clear();
        self.unfit = Some(!self.fitted.is_empty());
        self.filter_again();
    }

    fn lines(&self) -> Lines {
        let (rows, _) = self.held().size();
        let spare = if self.earlier.is_some() {
            0
        } else {
            let fill = (f32::from(self.room.height) / ROW) as usize;
            (rows + SPARE_ROWS).max(fill)
        };
        Lines {
            header: self.has_names(),
            count: rows.max(spare),
            only: self.only.as_ref().map(|only| only.rows.clone()),
        }
    }

    fn width(&self, col: usize) -> f32 {
        let fitted = || self.fitted.get(col).copied().unwrap_or(EMPTY_WIDTH);
        self.given.get(&col).copied().unwrap_or_else(fitted)
    }

    fn layout(&self) -> Layout {
        let (_, width) = self.held().size();
        let room = f32::from(self.room.width);
        let mut starts = vec![0.0];
        let mut end = 0.0;
        // Columns past the last one fill the page, and there is always one to write in.
        for col in 0.. {
            if col > width && end >= room {
                break;
            }
            end += self.width(col);
            starts.push(end);
        }
        let offset = self.scroll.offset();
        let bounds = self.scroll.bounds().size;
        Layout {
            lines: self.lines(),
            starts,
            scrolled: (
                f32::from(-offset.x).round().max(0.0),
                f32::from(-offset.y).round().max(0.0),
            ),
            view: (bounds.width.into(), bounds.height.into()),
        }
    }

    /// Scrolls until `place` is in view.
    fn reveal(&self, place: Place) {
        let (x, y) = self.layout().scrolled_to(place, DOCK_CLEARANCE.into());
        self.scroll.set_offset(point(px(-x), px(-y)));
    }

    /// The cells picked, without those of hidden rows.
    fn block(&self) -> Block {
        let area = self.selection.area();
        Block {
            rows: self.lines().rows(area.from.row, area.to.row),
            cols: area.cols(),
        }
    }

    /// Finds the rows of the filter again, after rows came, went or changed places.
    fn filter_again(&mut self) {
        let Some(only) = self.only.take() else {
            return;
        };
        self.only = self.rows_with(only.col, only.shown);
    }

    fn rows_with(&self, col: usize, shown: String) -> Option<Only> {
        let held = self.held();
        let from = usize::from(self.has_names());
        let rows: Vec<_> = (from..held.size().0)
            .filter(|row| held.shown(Place::new(*row, col)) == shown)
            .collect();
        (!rows.is_empty()).then(|| Only {
            col,
            shown,
            rows: Rc::new(rows),
        })
    }
}

/// What a change does to the rows and columns there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moves {
    Nothing,
    /// Cells are not where they were.
    Cells,
}

impl FilePage {
    fn table(&self) -> Option<&TableState> {
        self.document.table.as_ref()
    }

    fn table_mut(&mut self) -> Option<&mut TableState> {
        self.document.table.as_mut()
    }

    /// The cells are the whole file as it is now.
    fn can_edit_table(&self) -> bool {
        self.document.is_loaded()
            && !self.document.is_partial()
            && self.detached_reason.is_none()
            && self
                .table()
                .is_some_and(|table| table.earlier.is_none() && !table.source)
    }

    /// Puts `held` on screen as the file.
    pub(super) fn load_table(&mut self, held: Held, cx: &mut Context<Self>) {
        if let Some(table) = self.table_mut() {
            let calculated = !held.results.is_empty();
            table.load(held);
            if !calculated {
                self.calculate_table(cx);
            }
        }
    }

    /// Changes the table, as one step to undo.
    fn change_table(
        &mut self,
        moves: Moves,
        change: impl FnOnce(&mut Sheet),
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_table() {
            return;
        }
        let Some(table) = self.table_mut() else {
            return;
        };
        let mut sheet = table.now.sheet.clone();
        change(&mut sheet);
        if sheet == table.now.sheet {
            return;
        }
        let now = table.now.changed(sheet, moves);
        let before = std::mem::replace(&mut table.now, now);
        table.undo.push(Step {
            sheet: before.sheet,
            selection: table.selection,
        });
        if table.undo.len() > UNDO {
            table.undo.remove(0);
        }
        table.redo.clear();
        self.table_changed(moves, cx);
    }

    /// Brings all that follows from the cells up to them.
    fn table_changed(&mut self, moves: Moves, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        table.unfit = Some(true);
        self.calculate_table(cx);
        if let Some(table) = self.table_mut() {
            if moves == Moves::Cells {
                table.filter_again();
            }
            table.look_again();
        }
        self.sync_selection(cx);
        cx.notify();
    }

    /// Works out the formulas on screen: at once, or behind the page when there are many.
    fn calculate_table(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        table.too_much = false;
        let held = table.earlier.as_mut().unwrap_or(&mut table.now);
        let (now, began) = (now(), Instant::now());
        if !table.slow
            && let Some(results) = held.sheet.calculate(now, READ_AT_ONCE)
        {
            held.results = Arc::new(results);
            table.slow = began.elapsed() > SLOW;
            return;
        }
        table.slow = true;
        let (sheet, text) = (held.sheet.clone(), held.text.clone());
        let work = cx
            .background_executor()
            .spawn(async move { sheet.calculate(now, READ_AT_MOST) });
        cx.spawn(async move |this, cx| {
            let results = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(table) = this.table_mut() else {
                    return;
                };
                let held = table.earlier.as_mut().unwrap_or(&mut table.now);
                if held.text != text {
                    return;
                }
                match results {
                    Some(results) => {
                        held.results = Arc::new(results);
                        table.unfit = Some(true);
                    }
                    None => table.too_much = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn undo_table(&mut self, again: bool, cx: &mut Context<Self>) {
        if !self.can_edit_table() {
            return;
        }
        let Some(table) = self.table_mut() else {
            return;
        };
        let (from, to) = if again {
            (&mut table.redo, &mut table.undo)
        } else {
            (&mut table.undo, &mut table.redo)
        };
        let Some(step) = from.pop() else { return };
        let now = table.now.changed(step.sheet, Moves::Cells);
        to.push(Step {
            sheet: std::mem::replace(&mut table.now, now).sheet,
            selection: table.selection,
        });
        table.selection = step.selection;
        self.table_changed(Moves::Cells, cx);
        if let Some(table) = self.table() {
            table.reveal(table.selection.cell);
        }
    }

    // ---- Writing in a cell ----

    /// Something was typed while no cell was open: it goes into the picked one.
    fn table_typed(&mut self, cx: &mut Context<Self>) {
        let can_edit = self.can_edit_table();
        let Some(table) = self.table_mut() else {
            return;
        };
        if table.typing.is_none() && !table.spent {
            if table.field.read(cx).text().len() == 0 {
                return;
            }
            if can_edit {
                table.typing = Some(Typing {
                    place: table.selection.cell,
                    opened: false,
                    pointed: None,
                });
                table.reveal(table.selection.cell);
            } else {
                table.spent = true;
            }
        }
        cx.notify();
    }

    /// Opens the picked cell to change what is in it.
    fn open_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit_table() {
            return;
        }
        let Some(table) = self.table_mut() else {
            return;
        };
        let place = table.selection.cell;
        table.typing = Some(Typing {
            place,
            opened: true,
            pointed: None,
        });
        table.spent = false;
        let text = table.now.sheet.cell(place).to_owned();
        table.reveal(place);
        table.field.clone().update(cx, |field, cx| {
            let end = text.len();
            field.set_value(text, window, cx);
            field.set_selected_range(end..end, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    /// Keeps what was written in the open cell.
    pub(super) fn close_cell(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        let Some(typing) = table.typing.take() else {
            return;
        };
        table.spent = true;
        let text = formula::closed(&table.field.read(cx).value());
        self.change_table(Moves::Nothing, |sheet| sheet.set(typing.place, &text), cx);
        cx.notify();
    }

    /// Leaves the open cell as it was.
    fn leave_cell(&mut self, cx: &mut Context<Self>) {
        if let Some(table) = self.table_mut() {
            table.typing = None;
            table.spent = true;
            cx.notify();
        }
    }

    /// Names `area` in the formula being written, in place of what the last click named.
    fn name_in_formula(
        &mut self,
        from: Place,
        to: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(table) = self.table_mut() else {
            return;
        };
        let Some(typing) = &mut table.typing else {
            return;
        };
        let name = Area::between(from, to).name();
        let mut text = table.field.read(cx).value().to_string();
        let caret = table.field.read(cx).cursor();
        let at = match &typing.pointed {
            Some((_, at)) => at.clone(),
            None => caret..caret,
        };
        text.replace_range(at.clone(), &name);
        let end = at.start + name.len();
        typing.pointed = Some((from, at.start..end));
        table.field.clone().update(cx, |field, cx| {
            field.set_value(text, window, cx);
            field.set_selected_range(end..end, cx);
        });
        cx.notify();
    }

    /// A click on a cell names it in the formula being written: right after a sign or a bracket,
    /// or in place of what the last click named.
    fn names_cells(&self, cx: &App) -> bool {
        let Some(table) = self.table() else {
            return false;
        };
        let Some(typing) = &table.typing else {
            return false;
        };
        let field = table.field.read(cx);
        let caret = field.cursor();
        match &typing.pointed {
            Some((_, at)) if at.end == caret => true,
            _ => formula::takes_cells(&field.value(), caret),
        }
    }

    // ---- What is picked ----

    fn pick_cells(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if let Some(table) = self.table_mut() {
            let same = table.selection.area() == selection.area();
            table.selection = selection;
            table.picked = true;
            table.row_began = None;
            table.reveal(match selection.whole {
                Whole::No if same => selection.cell,
                Whole::No => selection.to,
                // What is in view along the row or the column stays there.
                Whole::Rows => Place::new(selection.to.row, table.first_shown().col),
                Whole::Cols => Place::new(table.first_shown().row, selection.to.col),
            });
        }
        self.sync_selection(cx);
        cx.notify();
    }

    /// The cells the team hears of. A single empty one says nothing.
    pub(super) fn table_selection(&self) -> Option<Picked> {
        let table = self.table().filter(|table| table.picked)?;
        let area = table.selection.area();
        let empty = area.is_one() && table.held().is_empty(area.from);
        let area = match table.selection.whole {
            Whole::No => area,
            _ => table.held().within(area)?,
        };
        (!empty).then(|| Picked {
            label: area.name(),
            place: None,
        })
    }

    pub(super) fn drop_table_selection(&mut self) {
        if let Some(table) = self.table_mut() {
            table.picked = false;
        }
    }

    /// Shows the text of the file, or its cells again.
    pub(super) fn switch_table_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_cell(cx);
        let Some(input) = self.document.input.clone() else {
            return;
        };
        let Some(table) = self.table_mut() else {
            return;
        };
        table.source = !table.source;
        if table.source {
            let text = table.text();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        } else {
            let text = input.read(cx).value();
            if text != table.now.text {
                self.load_table(Held::read(text), cx);
            }
        }
        cx.notify();
    }
}

impl TableState {
    /// The cells of `new` that were others when the file held `old`, for the cursor of the bot
    /// that changed them.
    pub(super) fn change(&self, old: &str, new: &Held) -> Option<Change> {
        let area = if self.now.text == old {
            self.now.sheet.changed(&new.sheet)?
        } else {
            Sheet::read(old).changed(&new.sheet)?
        };
        let name = area.name();
        Some(Change {
            verb: ChangeVerb::Editing,
            about: String::new(),
            spots: vec![format!("{CELLS}{name}")],
            what: Some(name),
        })
    }

    /// The first cell in view that scrolls.
    fn first_shown(&self) -> Place {
        let layout = self.layout();
        let row = layout.lines.row(layout.lines_shown().start);
        Place::new(row.unwrap_or(0), layout.cols_shown().start)
    }
}

const CELLS: &str = "cells-";

/// The cells a mark's key names.
fn cells_of(key: &str) -> Option<Area> {
    let name = format!("={}", key.strip_prefix(CELLS)?);
    let (cells, _) = formula::named_cells(&name).into_iter().next()?;
    Some(cells.area(usize::MAX))
}
