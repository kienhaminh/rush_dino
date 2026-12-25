//! Draws a table and follows the pointer over it.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, FontWeight, Hitbox, HitboxBehavior, Hsla,
    InteractiveElement as _, IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Point, ShapedLine, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextAlign, TextRun, WeakEntity, Window, canvas,
    div, fill, outline, point, px, size,
};
use gpui_component::{Sizable as _, input::Textarea};

use super::layout::{LETTERS, Layout, ROW, Spot};
use super::{Drag, FilePage, Held, LEAST_WIDTH, Selection, TableState, Whole, keys, tools};
use crate::models::sheet::{
    Area, Place, Value,
    formula::{self, Cells},
    place::column_name,
};
use crate::theme::menu::ContextMenu as _;
use crate::theme::{
    DOCK_CLEARANCE, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TypeScale as _, line_height,
};

/// The room between a cell's edge and its text.
const INSET: f32 = 8.0;
/// The widest a column gets on its own, and the widest a cell gets while it is written in.
const FIT_WIDTH: f32 = 280.0;
pub(super) const WRITE_WIDTH: f32 = 420.0;
/// How many of a column's longest texts are measured to fit it.
const MEASURED: usize = 3;
/// The most letters of a cell that are drawn: more than its widest column shows.
const LETTERS_DRAWN: usize = 400;
/// A number that does not fit is not shown in part, as that would be another number.
const TOO_NARROW: &str = "###";

fn shape(
    text: &str,
    font_size: Pixels,
    weight: FontWeight,
    color: Hsla,
    window: &Window,
) -> ShapedLine {
    let text: String = text
        .chars()
        .take(LETTERS_DRAWN)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let run = TextRun {
        len: text.len(),
        font: gpui::Font {
            weight,
            ..window.text_style().font()
        },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text), font_size, &[run], None)
}

impl TableState {
    /// Measures the columns whose cells changed.
    fn fit(&mut self, window: &Window) {
        let Some(grow_only) = self.unfit.take() else {
            return;
        };
        let held = self.held();
        let (rows, cols) = held.size();
        let fitted = (0..cols)
            .map(|col| {
                let mut longest: Vec<(usize, Cow<str>)> = Vec::new();
                for row in 0..rows {
                    let shown = held.shown(Place::new(row, col));
                    let count = shown.chars().count();
                    if longest.len() < MEASURED || longest.iter().any(|(least, _)| *least < count) {
                        longest.push((count, shown));
                        longest.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
                        longest.truncate(MEASURED);
                    }
                }
                let wide = |text: &str| {
                    let line = shape(
                        text,
                        TYPE_SECONDARY,
                        FontWeight::MEDIUM,
                        gpui::black(),
                        window,
                    );
                    f32::from(line.width)
                };
                let widest = longest
                    .iter()
                    .map(|(_, text)| wide(text))
                    .fold(0.0, f32::max);
                let needed = (widest + INSET * 2.0 + 2.0).ceil();
                let least = if longest.iter().all(|(count, _)| *count == 0) {
                    super::EMPTY_WIDTH
                } else {
                    LEAST_WIDTH * 1.5
                };
                let before = match grow_only {
                    true => self.fitted.get(col).copied().unwrap_or(super::EMPTY_WIDTH),
                    false => 0.0,
                };
                needed.clamp(least, FIT_WIDTH).max(before)
            })
            .collect();
        self.fitted = fitted;
    }
}

impl FilePage {
    /// The version on screen, if it is an earlier one.
    fn show_earlier_table(&mut self, cx: &mut Context<Self>) {
        let earlier = self.document.earlier_text();
        let Some(table) = &self.document.table else {
            return;
        };
        if earlier == table.earlier.as_ref().map(|held| held.text.as_ref()) {
            return;
        }
        let earlier = earlier.map(|text| Held::read(text.to_owned()));
        let shown = earlier.is_some();
        self.close_cell(cx);
        if let Some(table) = self.table_mut() {
            table.earlier = earlier;
            table.unfit = Some(false);
            table.filter_again();
            table.look_again();
        }
        if shown {
            self.calculate_table(cx);
        }
    }

    pub(in super::super) fn render_table(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.show_earlier_table(cx);
        let can_edit = self.can_edit_table();
        let Some(table) = self.table_mut() else {
            return div().into_any_element();
        };
        table.room = window.viewport_size();
        if std::mem::take(&mut table.spent) {
            // Seen by `table_typed` as empty, which is nothing typed.
            table
                .field
                .clone()
                .update(cx, |field, cx| field.set_value("", window, cx));
        }
        table.fit(window);
        let layout = table.layout();
        let whole = layout.whole();
        let picture = Picture {
            held: table.held().clone(),
            names: table.has_names(),
            selection: table.selection,
            typing: table.typing.as_ref().map(|typing| typing.place),
            named: table.named_cells(&rush, cx),
            hits: table.hits_shown(),
            dragging: table.drag.is_some(),
            layout: layout.clone(),
            rush,
        };
        let (marks, store) = (self.table_marks(&layout), self.marks.clone());
        let field = self.table_field(&layout, can_edit, &rush, window, cx);
        let dock = self.table_dock(&rush, cx);
        let page = cx.entity().downgrade();
        let menu = page.clone();
        let Some(table) = self.table() else {
            return div().into_any_element();
        };
        let grid = div()
            .id("table")
            .relative()
            .size_full()
            .overflow_hidden()
            .type_size(TYPE_SECONDARY)
            .child(
                div()
                    .id("table-scroll")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&table.scroll)
                    .child(div().w(whole.width).h(whole.height + DOCK_CLEARANCE)),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        let mut picture = picture;
                        picture.layout.view = (bounds.size.width.into(), bounds.size.height.into());
                        for (key, name, area) in marks {
                            let spot = picture.layout.bounds(area) + bounds.origin;
                            store.add(key, name, spot, bounds);
                        }
                        let edges = picture.edges(bounds, window);
                        (picture, edges, page)
                    },
                    |bounds, (picture, edges, page), window, cx| {
                        for edge in &edges {
                            window.set_cursor_style(CursorStyle::ResizeColumn, edge);
                        }
                        if picture.dragging {
                            follow_drag(page, window);
                        }
                        picture.paint(bounds, window, cx);
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.table_pressed(event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.table_menu_asked(event, window, cx);
                }),
            )
            .context_menu(move |popup, _, cx| tools::table_menu(popup, &menu, cx));
        keys::with_keys(div().relative().size_full(), cx)
            .child(grid)
            .children(field)
            .children(dock)
            .into_any_element()
    }

    /// The field over the open cell. While none is open it is there unseen, to take what is typed.
    fn table_field(
        &self,
        layout: &Layout,
        can_edit: bool,
        rush: &RushTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let table = self.table()?;
        let place = match &table.typing {
            Some(typing) => typing.place,
            None => table.selection.cell,
        };
        let bounds = layout.bounds(Area::between(place, place));
        let room = (layout.view.0 - f32::from(bounds.left()) - INSET).max(LEAST_WIDTH);
        let widest = WRITE_WIDTH.min(room).max(bounds.size.width.into());
        // The field breaks its lines by the width it had, so it always has the most it may take.
        // At this size it leaves 4 px beside its text.
        let field = div().w(px(widest - 3.0)).child(
            Textarea::new(&table.field)
                .appearance(false)
                .bordered(false)
                .readonly(!can_edit)
                .aria_label(format!("Cell {}", place.name()))
                .xsmall()
                .w_full()
                .px(px(INSET - 5.0))
                .py(px(
                    (ROW - 3.0 - f32::from(line_height(TYPE_SECONDARY))) / 2.0
                ))
                .type_size(TYPE_SECONDARY),
        );
        let frame = div()
            .absolute()
            .left(bounds.left())
            .top(bounds.top())
            .overflow_hidden();
        if table.typing.is_none() {
            return Some(
                frame
                    .size(px(1.0))
                    .opacity(0.0)
                    .child(field)
                    .into_any_element(),
            );
        }
        let text = table.field.read(cx).value();
        let needed = text
            .lines()
            .map(|line| shape(line, TYPE_SECONDARY, FontWeight::NORMAL, rush.text, window).width)
            .fold(px(0.0), Pixels::max);
        let width = (f32::from(needed) + INSET * 4.0)
            .min(widest)
            .max(bounds.size.width.into());
        // Its edge runs along the lines around the cell.
        Some(
            frame
                .debug_selector(|| "open-cell".into())
                .ml(px(-1.0))
                .mt(px(-1.0))
                .w(px(width + 1.0))
                .min_h(px(ROW + 1.0))
                .bg(rush.raised)
                .border_2()
                .border_color(rush.accent)
                .shadow(rush.shadow_lift())
                .occlude()
                .child(field)
                .into_any_element(),
        )
    }

    /// Where the bots' cursors can rest: on the cells they changed, and on the columns by name.
    fn table_marks(&self, layout: &Layout) -> Vec<(String, String, Area)> {
        let Some(table) = self.table() else {
            return Vec::new();
        };
        let changed = self
            .cursors
            .cursors
            .iter()
            .filter_map(|cursor| self.cursors.last_change(cursor))
            .flat_map(|change| &change.spots)
            .filter_map(|key| Some((key.clone(), String::new(), super::cells_of(key)?)));
        let names = layout.cols_shown().filter(|_| table.has_names());
        let names = names.map(|col| {
            let place = Place::new(0, col);
            let name = table.held().shown(place).into_owned();
            (format!("column-{col}"), name, Area::between(place, place))
        });
        changed.chain(names).collect()
    }

    // ---- The pointer ----

    fn table_pressed(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names_cells = self.names_cells(cx);
        let Some(table) = self.table_mut() else {
            return;
        };
        let at = event.position - table.scroll.bounds().origin;
        let spot = table.layout().spot(at);
        if let Spot::Cell(place) = spot
            && names_cells
        {
            let pointed = table
                .typing
                .as_ref()
                .and_then(|typing| typing.pointed.as_ref());
            let from = match pointed {
                Some((from, _)) if event.modifiers.shift => *from,
                _ => place,
            };
            table.drag = Some(Drag::Named);
            self.name_in_formula(from, place, window, cx);
            self.focus_table(window, cx);
            cx.stop_propagation();
            return;
        }
        self.close_cell(cx);
        let Some(table) = self.table_mut() else {
            return;
        };
        if table.layout().is_past(at) {
            self.focus_table(window, cx);
            cx.stop_propagation();
            return;
        }
        let last = table.held().area().map_or(Place::default(), |area| area.to);
        let picked = table.selection;
        let whole = |from: Place, to: Place, whole: Whole| Selection {
            whole,
            ..Selection::of(from, to)
        };
        let more = event.modifiers.shift;
        let selection = match spot {
            Spot::Corner => Some(Selection::of(Place::default(), last)),
            Spot::Edge(col) => {
                if event.click_count > 1 {
                    table.given.remove(&col);
                    table.fitted.truncate(table.held().size().1);
                    table.unfit = Some(false);
                } else {
                    table.drag = Some(Drag::Width {
                        col,
                        from: at.x.into(),
                        width: table.width(col),
                    });
                }
                None
            }
            Spot::Letter(col) => {
                let from = if more { picked.from.col } else { col };
                Some(whole(
                    Place::new(0, from),
                    Place::new(last.row, col),
                    Whole::Cols,
                ))
            }
            Spot::Number(row) => {
                let from = if more { picked.from.row } else { row };
                Some(whole(
                    Place::new(from, 0),
                    Place::new(row, last.col),
                    Whole::Rows,
                ))
            }
            Spot::Cell(place) if more => Some(Selection {
                to: place,
                whole: Whole::No,
                ..picked
            }),
            Spot::Cell(place) => Some(Selection::one(place)),
        };
        if let Some(selection) = selection {
            table.drag = (spot != Spot::Corner).then_some(Drag::Cells);
            self.pick_cells(selection, cx);
        }
        self.focus_table(window, cx);
        if event.click_count == 2 && matches!(spot, Spot::Cell(_)) {
            self.open_cell(window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The menu is for the cells picked, or for the one under the pointer when it is another.
    fn table_menu_asked(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_cell(cx);
        let Some(table) = self.table() else { return };
        let at = event.position - table.scroll.bounds().origin;
        let last = table.held().area().map_or(Place::default(), |area| area.to);
        let area = table.selection.area();
        let selection = match table.layout().spot(at) {
            _ if table.layout().is_past(at) => None,
            Spot::Letter(col) | Spot::Edge(col)
                if !(area.cols().contains(&col) && table.selection.whole == Whole::Cols) =>
            {
                Some(Selection {
                    whole: Whole::Cols,
                    ..Selection::of(Place::new(0, col), Place::new(last.row, col))
                })
            }
            Spot::Number(row)
                if !(area.rows().contains(&row) && table.selection.whole == Whole::Rows) =>
            {
                Some(Selection {
                    whole: Whole::Rows,
                    ..Selection::of(Place::new(row, 0), Place::new(row, last.col))
                })
            }
            Spot::Cell(place) if !area.holds(place) => Some(Selection::one(place)),
            _ => None,
        };
        if let Some(selection) = selection {
            self.pick_cells(selection, cx);
        }
        self.focus_table(window, cx);
    }

    fn table_dragged(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table_mut() else {
            return;
        };
        let at = at - table.scroll.bounds().origin;
        let spot = table.layout().spot(at);
        let under = match spot {
            Spot::Corner => Place::default(),
            Spot::Letter(col) | Spot::Edge(col) => Place::new(table.first_shown().row, col),
            Spot::Number(row) => Place::new(row, table.first_shown().col),
            Spot::Cell(place) => place,
        };
        match table.drag {
            Some(Drag::Width { col, from, width }) => {
                let width = (width + f32::from(at.x) - from).round().max(LEAST_WIDTH);
                table.given.insert(col, width);
                cx.notify();
            }
            Some(Drag::Named) => {
                let typing = table.typing.as_ref();
                let from = typing.and_then(|typing| Some(typing.pointed.as_ref()?.0));
                if let Some(from) = from {
                    self.name_in_formula(from, under, window, cx);
                }
            }
            Some(Drag::Cells) => {
                let picked = table.selection;
                let to = match picked.whole {
                    Whole::No => under,
                    Whole::Rows => Place::new(under.row, picked.to.col),
                    Whole::Cols => Place::new(picked.to.row, under.col),
                };
                if to != picked.to {
                    self.pick_cells(Selection { to, ..picked }, cx);
                }
            }
            None => {}
        }
    }
}

/// Goes on with a drag wherever the pointer is in the window, until its button is let go.
fn follow_drag(page: WeakEntity<FilePage>, window: &mut Window) {
    let moved = page.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.capture() {
            let _ = moved.update(cx, |this, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.table_dragged(event.position, window, cx);
                } else if let Some(table) = this.table_mut() {
                    // It was let go outside the window.
                    table.drag = None;
                }
            });
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.capture() {
            let _ = page.update(cx, |this, cx| {
                if let Some(table) = this.table_mut() {
                    table.drag = None;
                    cx.notify();
                }
            });
        }
    });
}

impl TableState {
    /// The cells the formula being written names, each in its own color.
    fn named_cells(&self, rush: &RushTheme, cx: &App) -> Vec<(Area, Hsla)> {
        if self.typing.is_none() {
            return Vec::new();
        }
        let series = rush.series;
        let colors = [
            series.indigo,
            series.green,
            series.magenta,
            series.amber,
            series.pink,
        ];
        let text = self.field.read(cx).value();
        let held = self.held();
        let area = |cells: Cells| {
            match cells {
                Cells::Filled(from) => held.results.filled(from.place),
                _ => None,
            }
            .unwrap_or_else(|| cells.area(held.size().0))
        };
        formula::named_cells(&text)
            .into_iter()
            .zip(colors.into_iter().cycle())
            .map(|((cells, _), color)| (area(cells), color))
            .collect()
    }
}

/// All that is drawn of a table.
struct Picture {
    held: Held,
    layout: Layout,
    names: bool,
    selection: Selection,
    typing: Option<Place>,
    named: Vec<(Area, Hsla)>,
    hits: Rc<Vec<Place>>,
    dragging: bool,
    rush: RushTheme,
}

impl Picture {
    /// Where the pointer can take hold of a column's edge.
    fn edges(&self, bounds: Bounds<Pixels>, window: &mut Window) -> Vec<Hitbox> {
        let cols = self.layout.cols_shown();
        cols.map(|col| {
            let place = Place::new(0, col);
            let right = self.layout.bounds(Area::between(place, place)).right();
            let edge = Bounds::new(
                bounds.origin + point(right - px(4.0), px(0.0)),
                size(px(8.0), px(LETTERS)),
            );
            window.insert_hitbox(edge, HitboxBehavior::Normal)
        })
        .collect()
    }

    fn paint(&self, page: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let gutter = px(self.layout.gutter());
        let top = px(self.layout.top());
        let part = |from: Point<Pixels>, to: Point<Pixels>| {
            Bounds::from_corners(page.origin + from, page.origin + to)
        };
        let end = point(page.size.width, page.size.height);
        let still = 0..self.layout.lines.still();
        let moving = self.layout.lines_shown();
        let cells = [
            (part(point(gutter, top), end), moving.clone()),
            (
                part(point(gutter, px(LETTERS)), point(end.x, top)),
                still.clone(),
            ),
        ];
        for (area, lines) in &cells {
            clipped(*area, window, |window| {
                self.paint_cells(page.origin, *area, lines.clone(), window, cx);
            });
        }
        let numbers = [
            (part(point(px(0.0), top), point(gutter, end.y)), moving),
            (part(point(px(0.0), px(LETTERS)), point(gutter, top)), still),
        ];
        for (area, lines) in numbers {
            clipped(area, window, |window| {
                self.paint_numbers(page.origin, lines, window, cx);
            });
        }
        let letters = part(point(gutter, px(0.0)), point(end.x, px(LETTERS)));
        clipped(letters, window, |window| {
            self.paint_letters(page.origin, window, cx);
        });
        // The lines under the letters, beside the numbers and under the names.
        let rush = &self.rush;
        let line = |from, to, color| fill(part(from, to), color);
        window.paint_quad(line(
            point(gutter - px(1.0), px(0.0)),
            point(gutter, end.y.min(px(self.layout.bottom()))),
            rush.hair,
        ));
        window.paint_quad(line(
            point(px(0.0), px(LETTERS - 1.0)),
            point(end.x, px(LETTERS)),
            rush.hair,
        ));
        if self.layout.lines.still() > 0 {
            window.paint_quad(line(
                point(px(0.0), top - px(1.0)),
                point(end.x, top),
                rush.border_strong,
            ));
        }
        for (area, _) in &cells {
            let area =
                Bounds::from_corners(area.origin - point(px(1.0), px(1.0)), area.bottom_right());
            clipped(area, window, |window| self.paint_edges(page.origin, window));
        }
    }

    fn paint_cells(
        &self,
        origin: Point<Pixels>,
        shown: Bounds<Pixels>,
        lines: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let rush = &self.rush;
        let place = |area: Area| self.layout.bounds(area) + origin;
        let cols = self.layout.cols_shown();
        let picked = self.selection.area();
        if !picked.is_one() {
            window.paint_quad(fill(place(picked), rush.accent_surface));
        }
        for hit in self.hits.iter().filter(|hit| cols.contains(&hit.col)) {
            let area = Area::between(*hit, *hit);
            window.paint_quad(fill(place(area), rush.attention_surface));
        }
        for (area, color) in &self.named {
            window.paint_quad(fill(place(*area), color.opacity(0.08)));
        }
        for line in lines.clone() {
            let Some(row) = self.layout.lines.row(line) else {
                continue;
            };
            for col in cols.clone() {
                let at = Place::new(row, col);
                let bounds = place(Area::between(at, at));
                if self.typing != Some(at) {
                    self.paint_cell(at, bounds, shown, window, cx);
                }
                let right = bounds.right() - px(1.0);
                window.paint_quad(fill(
                    Bounds::from_corners(point(right, bounds.top()), bounds.bottom_right()),
                    rush.hair,
                ));
            }
            let first = Place::new(row, cols.start);
            let row = place(Area::between(first, Place::new(row, cols.end.max(1) - 1)));
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(row.left(), row.bottom() - px(1.0)),
                    row.bottom_right(),
                ),
                rush.hair,
            ));
        }
    }

    /// The edges of the picked cells and of those a formula names. They run along the lines around
    /// their cells, and so into those beside the numbers and under the letters.
    fn paint_edges(&self, origin: Point<Pixels>, window: &mut Window) {
        let around = |area: Area| {
            let bounds = self.layout.bounds(area) + origin;
            Bounds::from_corners(
                bounds.origin - point(px(1.0), px(1.0)),
                bounds.bottom_right(),
            )
        };
        let edge = |area, color| outline(around(area), color, gpui::BorderStyle::default());
        for (area, color) in &self.named {
            window.paint_quad(edge(*area, *color));
        }
        let cell = self.selection.cell;
        // All that the formula gives whose cell this is, or that fills it.
        if let Some(filled) = self.held.results.filled(cell) {
            window.paint_quad(edge(filled, self.rush.accent.opacity(0.5)));
        }
        let picked = self.selection.area();
        if !picked.is_one() {
            window.paint_quad(edge(picked, self.rush.accent));
        }
        if self.typing.is_none() && self.layout.lines.shows(cell.row) {
            let edge = edge(Area::between(cell, cell), self.rush.accent);
            window.paint_quad(edge.border_widths(px(2.0)));
        }
    }

    fn paint_cell(
        &self,
        at: Place,
        bounds: Bounds<Pixels>,
        shown: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.held.is_empty(at) {
            return;
        }
        let raw = self.held.sheet.cell(at);
        let rush = &self.rush;
        let value = self.held.value(at);
        let is_name = self.names && at.row == 0;
        let (weight, mut color) = match is_name {
            true => (FontWeight::MEDIUM, rush.text),
            false => (FontWeight::NORMAL, rush.text),
        };
        let waits = formula::is_formula(raw) && self.held.results.get(at).is_none();
        if waits {
            color = rush.text_subtle;
        }
        let text = match &value {
            Value::Fault(fault) => {
                color = rush.danger;
                fault.sign().into()
            }
            _ => self.held.shown(at),
        };
        let number = matches!(value, Value::Number(_)) && !waits;
        // The names of numbers stand over them, and so does what is wrong with one.
        let beside = is_name || matches!(value, Value::Fault(_));
        let right = number || beside && self.is_of_numbers(at.col);
        let room = bounds.size.width - px(INSET * 2.0);
        let mut line = shape(&text, TYPE_SECONDARY, weight, color, window);
        if number && line.width > room + px(1.0) {
            line = shape(TOO_NARROW, TYPE_SECONDARY, weight, rush.text_subtle, window);
        } else if line.width > room {
            let end = shape("…", TYPE_SECONDARY, weight, color, window).width;
            let fits = line.closest_index_for_x((room - end).max(px(0.0)));
            let text = format!("{}…", line.text[..fits].trim_end());
            line = shape(&text, TYPE_SECONDARY, weight, color, window);
        }
        let left = match right {
            true if line.width < room => bounds.right() - px(INSET) - line.width,
            _ => bounds.left() + px(INSET),
        };
        let tall = line_height(TYPE_SECONDARY);
        let origin = point(left, bounds.top() + (px(ROW - 1.0) - tall) / 2.0);
        let inner = Bounds::from_corners(
            bounds.origin,
            bounds.bottom_right() - point(px(INSET / 2.0), px(1.0)),
        );
        clipped(inner.intersect(&shown), window, |window| {
            let _ = line.paint(origin, tall, TextAlign::Left, None, window, cx);
        });
    }

    /// The first thing under a name is a number.
    fn is_of_numbers(&self, col: usize) -> bool {
        let below =
            (1..self.held.size().0.min(20)).map(|row| self.held.value(Place::new(row, col)));
        let first = below.into_iter().find(|value| *value != Value::Nothing);
        matches!(first, Some(Value::Number(_)))
    }

    fn paint_numbers(
        &self,
        origin: Point<Pixels>,
        lines: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let picked = self.selection.area();
        let whole = self.selection.whole == Whole::Rows;
        for line in lines {
            let Some(row) = self.layout.lines.row(line) else {
                continue;
            };
            let place = Place::new(row, 0);
            let cell = self.layout.bounds(Area::between(place, place)) + origin;
            let bounds = Bounds::new(
                point(origin.x, cell.top()),
                size(px(self.layout.gutter() - 1.0), px(ROW - 1.0)),
            );
            let on = picked.rows().contains(&row);
            self.paint_label(&(row + 1).to_string(), bounds, on, whole && on, window, cx);
        }
    }

    fn paint_letters(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let picked = self.selection.area();
        let whole = self.selection.whole == Whole::Cols;
        for col in self.layout.cols_shown() {
            let place = Place::new(0, col);
            let cell = self.layout.bounds(Area::between(place, place)) + origin;
            let bounds = Bounds::new(
                point(cell.left(), origin.y),
                size(cell.size.width - px(1.0), px(LETTERS - 1.0)),
            );
            let on = picked.cols().contains(&col);
            self.paint_label(&column_name(col), bounds, on, whole && on, window, cx);
            window.paint_quad(fill(
                Bounds::new(bounds.top_right(), size(px(1.0), px(LETTERS))),
                self.rush.hair,
            ));
        }
    }

    /// A letter or a number beside the cells: `on` with a picked cell in its line, `whole` when
    /// all of it is picked.
    fn paint_label(
        &self,
        text: &str,
        bounds: Bounds<Pixels>,
        on: bool,
        whole: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let rush = &self.rush;
        let color = match (on, whole) {
            (_, true) => rush.accent_text,
            (true, _) => rush.text,
            _ => rush.text_subtle,
        };
        if on {
            let face = if whole {
                rush.accent_surface
            } else {
                rush.selection
            };
            window.paint_quad(fill(bounds, face));
        }
        let line = shape(text, TYPE_MICRO, FontWeight::NORMAL, color, window);
        let tall = line_height(TYPE_MICRO);
        let origin = point(
            bounds.left() + (bounds.size.width - line.width) / 2.0,
            bounds.top() + (bounds.size.height - tall) / 2.0,
        );
        let _ = line.paint(origin, tall, TextAlign::Left, None, window, cx);
    }
}

fn clipped<R>(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    draw: impl FnOnce(&mut Window) -> R,
) -> R {
    window.with_content_mask(Some(gpui::ContentMask { bounds }), draw)
}
