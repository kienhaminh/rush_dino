//! What can be done with the picked cells: the dock under a table, its menu and its notices.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, IntoElement as _,
    ParentElement as _, Styled as _, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_kit_assets::IconName as KitIcon;

use super::super::header::notice_line;
use super::{FilePage, Moves, Selection, TableState, Whole};
use crate::models::sheet::{
    Block, Place, Results, Sheet, Summary, Value, formula::is_formula, without_accents,
};
use crate::theme::menu::{Menu, MenuItem};
use crate::theme::{
    RushTheme, TYPE_MICRO, TypeScale as _, action_icon, dock, dock_gap, dock_number,
    embedded_search, ghost_button,
};

/// The widest a formula or its fault is written in the dock.
const SAID_WIDTH: f32 = 520.0;
const MENU_WIDTH: f32 = 200.0;
/// How many cells of a long filter value the notice shows.
const VALUE_SHOWN: usize = 40;

/// The search of a table.
pub(super) struct Find {
    input: Entity<InputState>,
    wanted: String,
    /// The cells with the text, row by row, and which of them is picked.
    hits: Rc<Vec<Place>>,
    at: usize,
    _typed: Subscription,
}

/// The cells a summary is of.
pub(super) struct Summed {
    selection: Selection,
    results: Arc<Results>,
    only: Option<Rc<Vec<usize>>>,
}

impl Summed {
    fn is(&self, other: &Self) -> bool {
        // Every change to the table gives new results.
        self.selection == other.selection
            && Arc::ptr_eq(&self.results, &other.results)
            && self.only == other.only
    }
}

/// Something the menu or the dock does to the rows or columns picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Sort { down: bool },
    RowsIn { below: bool },
    RowsOut,
    ColsIn { right: bool },
    ColsOut,
    ShowOnly,
    Names,
    Cut,
    Copy,
    Paste,
}

fn many(count: usize, one: &str, more: &str) -> String {
    if count == 1 {
        one.to_owned()
    } else {
        format!("{count} {more}")
    }
}

impl TableState {
    /// The search goes over the cells as they are now.
    pub(super) fn look_again(&mut self) {
        let Some(find) = &self.find else { return };
        let hits = self.hits(&find.wanted);
        if let Some(find) = &mut self.find {
            find.at = find.at.min(hits.len().saturating_sub(1));
            find.hits = Rc::new(hits);
        }
    }

    pub(super) fn hits_shown(&self) -> Rc<Vec<Place>> {
        self.find
            .as_ref()
            .map(|find| find.hits.clone())
            .unwrap_or_default()
    }

    /// What the picked cells come to. Asked for again and again while the table scrolls.
    fn summary(&self) -> Summary {
        let held = self.held();
        let key = Summed {
            selection: self.selection,
            results: held.results.clone(),
            only: self.only.as_ref().map(|only| only.rows.clone()),
        };
        let mut summed = self.summed.borrow_mut();
        if let Some((of, summary)) = summed.as_ref()
            && of.is(&key)
        {
            return summary.clone();
        }
        let summary = held.sheet.summary(&self.picked_body(), &held.results);
        *summed = Some((key, summary.clone()));
        summary
    }

    pub(super) fn hits(&self, wanted: &str) -> Vec<Place> {
        let wanted = wanted.trim().to_lowercase();
        if wanted.is_empty() {
            return Vec::new();
        }
        // Typed without accents, it finds words with them too.
        let plain = without_accents(&wanted) == wanted;
        let held = self.held();
        let lines = self.lines();
        let (rows, cols) = held.size();
        let rows = lines.rows(0, rows.saturating_sub(1));
        let block = Block {
            rows,
            cols: 0..=cols.saturating_sub(1),
        };
        let found = block.places().filter(|place| {
            let shown = held.shown(*place);
            let shown = if plain {
                without_accents(&shown)
            } else {
                shown.to_lowercase()
            };
            shown.contains(&wanted)
        });
        found.collect()
    }

    /// The search field has the focus.
    pub(super) fn finds(&self, window: &Window, cx: &App) -> bool {
        self.find
            .as_ref()
            .is_some_and(|find| find.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// The rows under the names, of those picked.
    fn picked_body(&self) -> Block {
        let mut block = self.block();
        if self.selection.whole == Whole::Cols && self.has_names() {
            block.rows.retain(|row| *row > 0);
        }
        block
    }
}

impl FilePage {
    pub(super) fn act_on_table(&mut self, act: Act, cx: &mut Context<Self>) {
        let Some(table) = self.table() else { return };
        let picked = table.selection;
        let area = picked.area();
        let (rows, cols) = (area.height(), area.width());
        match act {
            Act::Sort { down } => {
                let (names, results) = (table.has_names(), table.now.results.clone());
                let col = picked.cell.col;
                let sort = |sheet: &mut Sheet| {
                    sheet.sort(col, down, names, &results);
                };
                self.change_table(Moves::Cells, sort, cx);
            }
            Act::RowsIn { below } => {
                let at = if below {
                    area.to.row + 1
                } else {
                    area.from.row
                };
                self.change_table(Moves::Cells, |sheet| sheet.insert_rows(at, rows), cx);
                let to = Place::new(at + rows - 1, picked.to.col);
                self.pick_cells(
                    Selection {
                        whole: picked.whole,
                        ..Selection::of(Place::new(at, picked.from.col), to)
                    },
                    cx,
                );
            }
            Act::RowsOut => {
                let hidden = table.block().rows;
                // Hidden rows between the picked ones stay.
                let out = |sheet: &mut Sheet| {
                    for row in hidden.iter().rev() {
                        sheet.remove_rows(*row..=*row);
                    }
                };
                self.change_table(Moves::Cells, out, cx);
                self.pick_cells(Selection::one(area.from), cx);
            }
            Act::ColsIn { right } => {
                let at = if right {
                    area.to.col + 1
                } else {
                    area.from.col
                };
                self.move_widths(at, cols as isize);
                self.change_table(Moves::Cells, |sheet| sheet.insert_cols(at, cols), cx);
                let to = Place::new(picked.to.row, at + cols - 1);
                self.pick_cells(
                    Selection {
                        whole: picked.whole,
                        ..Selection::of(Place::new(picked.from.row, at), to)
                    },
                    cx,
                );
            }
            Act::ColsOut => {
                self.move_widths(area.from.col, -(cols as isize));
                self.change_table(Moves::Cells, |sheet| sheet.remove_cols(area.cols()), cx);
                self.pick_cells(Selection::one(area.from), cx);
            }
            Act::ShowOnly => {
                let shown = table.held().shown(picked.cell).into_owned();
                let only = table.rows_with(picked.cell.col, shown);
                if let Some(table) = self.table_mut() {
                    table.only = only;
                }
                self.pick_cells(Selection::one(picked.cell), cx);
            }
            Act::Names => {
                if let Some(table) = self.table_mut() {
                    table.named = Some(!table.has_names());
                    table.filter_again();
                }
                cx.notify();
            }
            Act::Cut => self.copy_cells(true, cx),
            Act::Copy => self.copy_cells(false, cx),
            Act::Paste => self.paste_cells(cx),
        }
    }

    /// Widths go with their columns when some come in at `at` or go from there.
    fn move_widths(&mut self, at: usize, by: isize) {
        let can_edit = self.can_edit_table();
        let Some(table) = self.table_mut().filter(|_| can_edit) else {
            return;
        };
        let gone = at..at + by.min(0).unsigned_abs();
        let given = std::mem::take(&mut table.given);
        table.given = given
            .into_iter()
            .filter(|(col, _)| !gone.contains(col))
            .map(|(col, width)| {
                let col = if col >= at {
                    col.saturating_add_signed(by)
                } else {
                    col
                };
                (col, width)
            })
            .collect();
        let at = at.min(table.fitted.len());
        if by < 0 {
            let end = (at + gone.len()).min(table.fitted.len());
            table.fitted.drain(at..end);
        } else {
            let new = std::iter::repeat_n(super::EMPTY_WIDTH, by.unsigned_abs());
            table.fitted.splice(at..at, new);
        }
    }

    pub(super) fn show_all_rows(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        if table.only.take().is_some() {
            table.look_again();
            table.reveal(table.selection.cell);
            cx.notify();
        }
    }

    // ---- The search ----

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        let find = table.find.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let typed = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
                InputEvent::Change => this.found(None, cx),
                InputEvent::PressEnter { shift, .. } => this.found(Some(*shift), cx),
                _ => {}
            });
            Find {
                input,
                wanted: String::new(),
                hits: Rc::default(),
                at: 0,
                _typed: typed,
            }
        });
        find.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        table.find = None;
        window.focus(&table.focus_handle(cx), cx);
        cx.notify();
    }

    /// Goes to the first cell with the text from the picked one on, or to the one before or after
    /// it when `back` says which.
    fn found(&mut self, back: Option<bool>, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        let Some(find) = &table.find else { return };
        let wanted = find.input.read(cx).value().to_string();
        let hits = table.hits(&wanted);
        let here = table.selection.cell;
        let next = hits.partition_point(|hit| *hit < here);
        let on = hits.get(next) == Some(&here);
        let count = hits.len().max(1);
        let at = match back {
            None => next,
            Some(false) => next + usize::from(on),
            Some(true) => next + count - 1,
        } % count;
        let hit = hits.get(at).copied();
        if let Some(find) = &mut table.find {
            (find.wanted, find.hits, find.at) = (wanted, Rc::new(hits), at);
        }
        if let Some(hit) = hit {
            self.pick_cells(Selection::one(hit), cx);
        }
        cx.notify();
    }

    // ---- On screen ----

    /// The dock: the search while it is open, else what the picked cells have to say and what can
    /// be done with whole rows and columns.
    pub(super) fn table_dock(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let table = self.table()?;
        if let Some(find) = &table.find {
            return Some(dock(self.find_tools(find, rush, cx), rush).into_any_element());
        }
        if table.typing.is_some() {
            return None;
        }
        let picked = table.selection;
        let can_edit = self.can_edit_table();
        let held = table.held();
        let mut tools = Vec::new();
        let icon = |id: &'static str, icon, label: &'static str, act| {
            action_icon(id, icon, label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.act_on_table(act, cx);
                    this.focus_table(window, cx);
                }))
                .into_any_element()
        };
        match picked.whole {
            Whole::Cols if can_edit => {
                let is_still = held.is_still(picked.cell.col, table.has_names());
                if picked.area().width() == 1 && !is_still {
                    tools.push(icon(
                        "table-sort-up",
                        KitIcon::ArrowDownAZ,
                        "Sort A to Z",
                        Act::Sort { down: false },
                    ));
                    tools.push(icon(
                        "table-sort-down",
                        KitIcon::ArrowDownZA,
                        "Sort Z to A",
                        Act::Sort { down: true },
                    ));
                    tools.push(dock_gap(rush).into_any_element());
                }
                tools.extend([
                    icon(
                        "table-col-in",
                        KitIcon::BetweenVerticalStart,
                        "Insert on the right",
                        Act::ColsIn { right: true },
                    ),
                    icon("table-col-out", KitIcon::Trash, "Delete", Act::ColsOut),
                ]);
            }
            Whole::Rows if can_edit => tools.extend([
                icon(
                    "table-row-in",
                    KitIcon::BetweenHorizontalStart,
                    "Insert below",
                    Act::RowsIn { below: true },
                ),
                icon("table-row-out", KitIcon::Trash, "Delete", Act::RowsOut),
            ]),
            _ => {}
        }
        let said = if picked.area().is_one() {
            // What a formula is, or why it has no value.
            match (held.value(picked.cell), held.sheet.cell(picked.cell)) {
                (Value::Fault(fault), _) => vec![fault.why().to_owned()],
                (_, raw) if is_formula(raw) => vec![raw.to_owned()],
                _ => match held.results.filled(picked.cell) {
                    Some(filled) => {
                        let formula = held.sheet.cell(filled.from);
                        vec![format!("Filled from {}: {formula}", filled.from.name())]
                    }
                    None => Vec::new(),
                },
            }
        } else {
            let summary = table.summary();
            match summary.numbers {
                Some((sum, average)) => vec![
                    format!("Sum {}", sum.show()),
                    format!("Average {}", average.show()),
                    format!("Count {}", summary.count),
                ],
                None if summary.count > 1 => vec![format!("Count {}", summary.count)],
                None => Vec::new(),
            }
        };
        if !said.is_empty() && !tools.is_empty() {
            tools.push(dock_gap(rush).into_any_element());
        }
        if picked.area().is_one() {
            tools.extend(said.into_iter().map(|text| {
                div()
                    .px_2()
                    .max_w(px(SAID_WIDTH))
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .truncate()
                    .child(text)
                    .into_any_element()
            }));
        } else {
            tools.extend(said.into_iter().map(|text| dock_number(text, 0.0, rush)));
        }
        (!tools.is_empty()).then(|| dock(tools, rush).into_any_element())
    }

    fn find_tools(&self, find: &Find, rush: &RushTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = match find.hits.len() {
            0 if !find.wanted.trim().is_empty() => "None".to_owned(),
            0 => String::new(),
            count => format!("{} of {count}", find.at + 1),
        };
        let step = |id: &'static str, icon, label: &'static str, back: bool| {
            action_icon(id, icon, label)
                .on_click(cx.listener(move |this, _, _, cx| this.found(Some(back), cx)))
                .into_any_element()
        };
        vec![
            div()
                .w(px(220.0))
                // The search has a button to close it, and that clears it too.
                .child(embedded_search(&find.input, rush).cleanable(false))
                .into_any_element(),
            dock_number(count, 56.0, rush),
            step("table-find-back", KitIcon::ChevronUp, "Previous", true),
            step("table-find-next", KitIcon::ChevronDown, "Next", false),
            action_icon("table-find-close", KitIcon::X, "Close")
                .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx)))
                .into_any_element(),
        ]
    }

    pub(super) fn focus_table(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(table) = self.table() {
            window.focus(&table.focus_handle(cx), cx);
        }
    }

    /// What there is to say about the table on screen: which rows are hidden, or that its formulas
    /// are too many.
    pub(in super::super) fn table_notice(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let table = self.table().filter(|table| !table.source)?;
        if let Some(only) = &table.only {
            let all = table.held().size().0 - usize::from(table.has_names());
            let rows = many(all, "1 row", "rows");
            let mut value: String = only.shown.chars().take(VALUE_SHOWN).collect();
            if value.len() < only.shown.len() {
                value.push('…');
            }
            let is = match value.trim() {
                "" => "is empty".to_owned(),
                value => format!("is “{value}”"),
            };
            let name = table.name_of(only.col);
            let said = format!("Showing {} of {rows}, where {name} {is}", only.rows.len());
            let all = ghost_button("table-show-all")
                .label("Show all rows")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_all_rows(cx);
                    this.focus_table(window, cx);
                }))
                .into_any_element();
            return Some(notice_line(said, false, vec![all], rush));
        }
        table.too_much.then(|| {
            let said = "The formulas here read too many cells to work them all out.";
            notice_line(said, false, Vec::new(), rush)
        })
    }
}

/// The menu of the picked cells.
pub(super) fn table_menu(menu: Menu, page: &WeakEntity<FilePage>, cx: &App) -> Menu {
    let Some(page_now) = page.upgrade() else {
        return menu;
    };
    let this = page_now.read(cx);
    let Some(table) = this.table() else {
        return menu;
    };
    let with_keys = |label: String, keys: &'static str, act: Act| {
        let page = page.clone();
        MenuItem::new(label)
            .keys(keys)
            .on_click(move |_, window, cx| {
                let _ = page.update(cx, |this, cx| {
                    this.act_on_table(act, cx);
                    this.focus_table(window, cx);
                });
            })
    };
    let item = |label: String, act: Act| with_keys(label, "", act);
    let can_edit = this.can_edit_table();
    let picked = table.selection;
    let area = picked.area();
    let copy = with_keys("Copy".to_owned(), "⌘C", Act::Copy);
    let menu = menu.min_w(px(MENU_WIDTH));
    let menu = if can_edit {
        menu.item(with_keys("Cut".to_owned(), "⌘X", Act::Cut))
            .item(copy)
            .item(with_keys("Paste".to_owned(), "⌘V", Act::Paste))
    } else {
        menu.item(copy)
    };
    let shown = table.held().shown(picked.cell);
    let in_body = picked.cell.row >= usize::from(table.has_names())
        && picked.cell.row < table.held().size().0;
    let menu = if area.is_one() && in_body {
        let mut short: String = shown.chars().take(VALUE_SHOWN / 2).collect();
        if short.len() < shown.len() {
            short.push('…');
        }
        let label = if short.trim().is_empty() {
            "Show only empty ones".to_owned()
        } else {
            format!("Show only “{short}”")
        };
        menu.separator().item(item(label, Act::ShowOnly))
    } else {
        menu
    };
    if !can_edit {
        return menu;
    }
    let (rows, cols) = (area.height(), area.width());
    let mut menu = menu;
    if picked.whole != Whole::Rows {
        let is_still = table.held().is_still(picked.cell.col, table.has_names());
        if cols == 1 && !is_still {
            menu = menu
                .separator()
                .item(item("Sort A to Z".to_owned(), Act::Sort { down: false }))
                .item(item("Sort Z to A".to_owned(), Act::Sort { down: true }));
        }
        let word = many(cols, "column", "columns");
        menu = menu
            .separator()
            .item(item(
                format!("Insert {word} on the left"),
                Act::ColsIn { right: false },
            ))
            .item(item(
                format!("Insert {word} on the right"),
                Act::ColsIn { right: true },
            ))
            .item(item(format!("Delete {word}"), Act::ColsOut));
    }
    if picked.whole != Whole::Cols {
        let word = many(rows, "row", "rows");
        menu = menu
            .separator()
            .item(item(
                format!("Insert {word} above"),
                Act::RowsIn { below: false },
            ))
            .item(item(
                format!("Insert {word} below"),
                Act::RowsIn { below: true },
            ))
            .item(item(format!("Delete {word}"), Act::RowsOut));
    }
    if area.from.row == 0 && area.to.row == 0 {
        menu = menu
            .separator()
            .item(item("First row is names".to_owned(), Act::Names).checked(table.has_names()));
    }
    menu
}
