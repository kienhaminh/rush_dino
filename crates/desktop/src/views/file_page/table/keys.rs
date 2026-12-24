//! The keys of a table. Its field has the focus all the time, so what each key does in a text
//! (arrows, copy, undo) is taken from it here while no cell is open.

use gpui::{
    Action, ClipboardEntry, ClipboardItem, Context, InteractiveElement, KeyDownEvent, Window,
};
use gpui_base::actions::{SelectDown, SelectLeft, SelectRight, SelectUp};
use gpui_base::input::{
    Backspace, Copy, Cut, Delete, DeleteToBeginningOfLine, DeleteToEndOfLine, DeleteToNextWordEnd,
    DeleteToPreviousWordStart, Enter, Escape, IndentInline, MoveDown, MoveEnd, MoveHome, MoveLeft,
    MovePageDown, MovePageUp, MoveRight, MoveToEnd, MoveToNextWord, MoveToPreviousWord,
    MoveToStart, MoveUp, OutdentInline, Paste, Redo, Search, SelectAll, SelectToEnd,
    SelectToEndOfLine, SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStart,
    SelectToStartOfLine, Undo,
};

use super::layout::ROW;
use super::{FilePage, Moves, Selection, Whole};
use crate::models::sheet::{Area, Copied, Pasted, Place, Sheet, formula::is_formula};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
    One,
    Page,
    /// To the last cell before an empty one, or over empty ones to the next.
    Edge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Key {
    Go(Way, Reach),
    /// The same with the cells on the way.
    Take(Way, Reach),
    Enter {
        back: bool,
        /// Into all the cells picked.
        all: bool,
    },
    Tab(Way),
    Escape,
    Clear,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    All,
    Find,
}

/// `element` with the keys of a table.
pub(super) fn with_keys<E: InteractiveElement>(element: E, cx: &mut Context<FilePage>) -> E {
    use Reach::*;
    use Way::*;

    fn on<A: Action, E: InteractiveElement>(
        element: E,
        key: fn(&A) -> Key,
        cx: &mut Context<FilePage>,
    ) -> E {
        element.capture_action(cx.listener(move |this, action: &A, window, cx| {
            if this.table_key(key(action), window, cx) {
                cx.stop_propagation();
            }
        }))
    }

    macro_rules! keys {
        ($($action:ident => $key:expr,)*) => {{
            let element = element;
            $(let element = on(element, |_: &$action| $key, cx);)*
            element
        }};
    }
    let element = keys! {
        MoveUp => Key::Go(Up, One),
        MoveDown => Key::Go(Down, One),
        MoveLeft => Key::Go(Left, One),
        MoveRight => Key::Go(Right, One),
        MovePageUp => Key::Go(Up, Page),
        MovePageDown => Key::Go(Down, Page),
        MoveHome => Key::Go(Left, Edge),
        MoveEnd => Key::Go(Right, Edge),
        MoveToPreviousWord => Key::Go(Left, Edge),
        MoveToNextWord => Key::Go(Right, Edge),
        MoveToStart => Key::Go(Up, Edge),
        MoveToEnd => Key::Go(Down, Edge),
        SelectUp => Key::Take(Up, One),
        SelectDown => Key::Take(Down, One),
        SelectLeft => Key::Take(Left, One),
        SelectRight => Key::Take(Right, One),
        SelectToStartOfLine => Key::Take(Left, Edge),
        SelectToEndOfLine => Key::Take(Right, Edge),
        SelectToPreviousWordStart => Key::Take(Left, Edge),
        SelectToNextWordEnd => Key::Take(Right, Edge),
        SelectToStart => Key::Take(Up, Edge),
        SelectToEnd => Key::Take(Down, Edge),
        IndentInline => Key::Tab(Right),
        OutdentInline => Key::Tab(Left),
        Backspace => Key::Clear,
        Delete => Key::Clear,
        DeleteToBeginningOfLine => Key::Clear,
        DeleteToEndOfLine => Key::Clear,
        DeleteToPreviousWordStart => Key::Clear,
        DeleteToNextWordEnd => Key::Clear,
        Copy => Key::Copy,
        Cut => Key::Cut,
        Paste => Key::Paste,
        Undo => Key::Undo,
        Redo => Key::Redo,
        SelectAll => Key::All,
        Search => Key::Find,
        Escape => Key::Escape,
    };
    let enter = |action: &Enter| Key::Enter {
        back: action.shift,
        all: action.secondary,
    };
    on(element, enter, cx).on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
        if this.table_key_down(event, window, cx) {
            cx.stop_propagation();
        }
    }))
}

impl FilePage {
    /// Does what `key` asks of the table. The others are for the text of the open cell.
    fn table_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(table) = self.table().filter(|table| !table.source) else {
            return false;
        };
        if !table.focus_handle(cx).is_focused(window) {
            // The search field keeps the other keys.
            match key {
                Key::Escape if table.finds(window, cx) => self.close_find(window, cx),
                Key::Find if table.finds(window, cx) => self.open_find(window, cx),
                _ => return false,
            }
            return true;
        }
        let Some(typing) = table.typing.clone() else {
            self.table_command(key, window, cx);
            return true;
        };
        let formula = is_formula(&table.field.read(cx).value());
        match key {
            Key::Enter { back, all } => {
                self.close_cell(cx);
                if all {
                    self.repeat_cell(typing.place, cx);
                } else {
                    let way = if back { Way::Up } else { Way::Down };
                    self.go_on(way, cx);
                }
            }
            Key::Tab(way) => {
                self.close_cell(cx);
                self.go_on(way, cx);
            }
            Key::Escape => self.leave_cell(cx),
            Key::Go(way, Reach::One) if !typing.opened && !formula => {
                self.close_cell(cx);
                self.go(way, Reach::One, false, cx);
            }
            _ => return false,
        }
        true
    }

    fn table_command(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            Key::Go(way, reach) => self.go(way, reach, false, cx),
            Key::Take(way, reach) => self.go(way, reach, true, cx),
            // After Tab along a row, Enter goes on with the next one.
            Key::Enter {
                all: false,
                back: false,
            } if self.table().is_some_and(|table| table.row_began.is_some()) => {
                self.go_on(Way::Down, cx);
            }
            Key::Enter { all: false, .. } => self.open_cell(window, cx),
            Key::Enter { all: true, .. } => self.fill_cells(false, cx),
            Key::Tab(way) => self.go_on(way, cx),
            Key::Escape => self.let_go(window, cx),
            Key::Clear => self.clear_cells(cx),
            Key::Copy => self.copy_cells(false, cx),
            Key::Cut => self.copy_cells(true, cx),
            Key::Paste => self.paste_cells(cx),
            Key::Undo => self.undo_table(false, cx),
            Key::Redo => self.undo_table(true, cx),
            Key::All => self.pick_all(cx),
            Key::Find => self.open_find(window, cx),
        }
    }

    /// The keys that do nothing in a text.
    fn table_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(table) = self.table().filter(|table| !table.source) else {
            return false;
        };
        if !table.focus_handle(cx).is_focused(window) {
            return false;
        }
        let keys = &event.keystroke;
        let writing = table.typing.is_some();
        let field = table.field.clone();
        match keys.key.as_str() {
            "enter" if keys.modifiers.alt && writing => {
                field.update(cx, |field, cx| field.insert("\n", window, cx));
            }
            _ if writing => return false,
            "f2" => self.open_cell(window, cx),
            "d" if keys.modifiers.secondary(cx) => self.fill_cells(false, cx),
            "r" if keys.modifiers.secondary(cx) => self.fill_cells(true, cx),
            "up" if keys.modifiers.secondary(cx) => self.go(Way::Up, Reach::Edge, false, cx),
            "down" if keys.modifiers.secondary(cx) => self.go(Way::Down, Reach::Edge, false, cx),
            _ => return false,
        }
        true
    }

    // ---- Moving ----

    fn go(&mut self, way: Way, reach: Reach, take: bool, cx: &mut Context<Self>) {
        let Some(table) = self.table() else { return };
        let picked = table.selection;
        let from = if take { picked.to } else { picked.cell };
        let to = table.next(from, way, reach);
        let selection = if take {
            Selection { to, ..picked }
        } else {
            Selection::one(to)
        };
        self.pick_cells(selection, cx);
    }

    /// The next cell to write in: within the picked ones when there are many.
    fn go_on(&mut self, way: Way, cx: &mut Context<Self>) {
        let Some(table) = self.table() else { return };
        let picked = table.selection;
        let area = picked.area();
        if area.is_one() || picked.whole != Whole::No {
            let began = table.row_began;
            let next = table.next(picked.cell, way, Reach::One);
            let next = match (way, began) {
                (Way::Down, Some(col)) => Place { col, ..next },
                _ => next,
            };
            self.pick_cells(Selection::one(next), cx);
            if let Some(table) = self.table_mut().filter(|_| way == Way::Right) {
                table.row_began = began.or(Some(picked.cell.col));
            }
            return;
        }
        let cell = table.next_within(area, way);
        self.pick_cells(Selection { cell, ..picked }, cx);
    }

    fn pick_all(&mut self, cx: &mut Context<Self>) {
        let Some(area) = self.table().and_then(|table| table.held().area()) else {
            return;
        };
        self.pick_cells(Selection::of(area.from, area.to), cx);
    }

    /// Escape lets go of one thing at a time: the search, the many cells, the hidden rows.
    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        if table.find.is_some() {
            self.close_find(window, cx);
        } else if !table.selection.area().is_one() {
            let cell = table.selection.cell;
            self.pick_cells(Selection::one(cell), cx);
        } else {
            self.show_all_rows(cx);
        }
    }

    // ---- Changing ----

    fn clear_cells(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table() else { return };
        let block = table.block();
        self.change_table(Moves::Nothing, |sheet| sheet.clear(&block), cx);
    }

    /// Repeats the first of the picked rows in the others, or the first column across.
    fn fill_cells(&mut self, across: bool, cx: &mut Context<Self>) {
        let Some(table) = self.table() else { return };
        let (block, results) = (table.block(), table.now.results.clone());
        let fill = |sheet: &mut Sheet| sheet.fill(&block, &results, across);
        self.change_table(Moves::Nothing, fill, cx);
    }

    /// Writes what is in `place` into every picked cell.
    fn repeat_cell(&mut self, place: Place, cx: &mut Context<Self>) {
        let Some(table) = self.table() else { return };
        let (block, results) = (table.block(), table.now.results.clone());
        self.change_table(
            Moves::Nothing,
            |sheet| {
                let one = Area::between(place, place).into();
                let copied = sheet.copied(&one, &results, false);
                sheet.paste(&Pasted::Cells(copied), &block, |ix| ix);
            },
            cx,
        );
    }

    pub(super) fn copy_cells(&mut self, cut: bool, cx: &mut Context<Self>) {
        let cut = cut && self.can_edit_table();
        let Some(table) = self.table() else { return };
        let held = table.held();
        let block = table.block();
        let copied = held.sheet.copied(&block, &held.results, cut);
        let text = held.sheet.copied_text(&block, &held.results);
        cx.write_to_clipboard(ClipboardItem::new_string_with_json_metadata(text, copied));
        if cut {
            self.clear_cells(cx);
        }
    }

    pub(super) fn paste_cells(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let pasted = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::String(text) => Some(match text.metadata_json::<Copied>() {
                Some(copied) => Pasted::Cells(copied),
                None => Pasted::Text(text.text().to_owned()),
            }),
            _ => None,
        });
        let (Some(pasted), Some(table)) = (pasted, self.table()) else {
            return;
        };
        let lines = table.lines();
        let block = table.block();
        let first = lines.line(table.selection.area().from.row);
        // Rows that are hidden stay as they are; past the last one there is room for all.
        let past = lines.len();
        let rows = table.held().size().0.max(lines.count);
        let row = |ix: usize| {
            let line = first + ix;
            lines.row(line).unwrap_or(rows + line - past)
        };
        let mut stands = None;
        self.change_table(
            Moves::Nothing,
            |sheet| stands = sheet.paste(&pasted, &block, row),
            cx,
        );
        if let Some(block) = stands
            && let (Some(from), Some(to)) = (block.rows.first(), block.rows.last())
        {
            let from = Place::new(*from, *block.cols.start());
            self.pick_cells(Selection::of(from, Place::new(*to, *block.cols.end())), cx);
        }
    }
}

impl super::TableState {
    /// The cell `reach` away from `from`, over hidden rows.
    fn next(&self, from: Place, way: Way, reach: Reach) -> Place {
        let layout = self.layout();
        let lines = &layout.lines;
        let line = lines.line(from.row);
        let last = (
            lines.len().saturating_sub(1),
            layout.cols().saturating_sub(1),
        );
        let at = |line: usize, col: usize| Place::new(lines.row(line).unwrap_or(from.row), col);
        let page = ((layout.view.1 - layout.top()) / ROW).max(2.0) as usize - 1;
        let step = |by: usize| match way {
            Way::Up => at(line.saturating_sub(by), from.col),
            Way::Down => at((line + by).min(last.0), from.col),
            Way::Left => at(line, from.col.saturating_sub(by)),
            Way::Right => at(line, (from.col + by).min(last.1)),
        };
        match reach {
            Reach::One => step(1),
            Reach::Page => step(page),
            Reach::Edge => {
                let held = self.held();
                let (rows, cols) = held.size();
                let empty = |place| held.is_empty(place);
                // Past the last cell there is nothing to look for.
                let end = match way {
                    Way::Up => line,
                    Way::Down => lines
                        .line(rows.saturating_sub(1))
                        .min(last.0)
                        .saturating_sub(line),
                    Way::Left => from.col,
                    Way::Right => cols.saturating_sub(from.col + 1),
                };
                let over_cells = !empty(from) && end > 0 && !empty(step(1));
                let stop = (1..=end).find(|by| {
                    let here = empty(step(*by));
                    if over_cells {
                        *by == end || empty(step(by + 1))
                    } else {
                        !here
                    }
                });
                step(stop.unwrap_or(end))
            }
        }
    }

    /// The cell after the one written in, row by row or column by column through `area`.
    fn next_within(&self, area: Area, way: Way) -> Place {
        let rows = self.lines().rows(area.from.row, area.to.row);
        let cell = self.selection.cell;
        let (row, col) = (
            rows.iter().position(|row| *row == cell.row).unwrap_or(0),
            cell.col - area.from.col,
        );
        let (height, width) = (rows.len().max(1), area.width());
        let count = height * width;
        let across = matches!(way, Way::Left | Way::Right);
        let at = if across {
            row * width + col
        } else {
            col * height + row
        };
        let back = matches!(way, Way::Left | Way::Up);
        let next = (at + if back { count - 1 } else { 1 }) % count;
        let (row, col) = if across {
            (next / width, next % width)
        } else {
            (next % height, next / height)
        };
        Place::new(
            rows.get(row).copied().unwrap_or(cell.row),
            area.from.col + col,
        )
    }
}
