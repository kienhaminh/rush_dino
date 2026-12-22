//! The one table for a grid of data in a chat: a Markdown table in a bot's reply, a widget's
//! table, a CSV or JSON list of records. It sits open on the page like the prose around it (no
//! frame or fill), its columns take the room their content needs, numbers line up on the right,
//! and text never wraps into a sliver. A table that would need slivers to fit the chat opens up
//! and scrolls sideways instead: it fades out on the side that holds more and shows a scrollbar
//! under its last row. At its top right, one button copies its contents and, on a table that is
//! cut off, another opens it whole in a dialog.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, ScrollHandle, StatefulInteractiveElement as _, Styled,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    WindowExt as _,
    clipboard::Clipboard,
    h_flex,
    scroll::{Scrollbar, ScrollbarMode},
    v_flex,
};

use super::{
    ActiveRushTheme as _, DIALOG_WIDTH_MD, DialogWidth, RushTheme, TYPE_SECONDARY, TypeScale as _,
    corner_icon, dialog_frame, dialog_title, line_height, titled,
};

/// The group every chat message row is, for a part of it that answers the row's hover.
pub const MESSAGE_GROUP: &str = "message-row";

/// How much room one column takes and how its cells line up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TableColumn {
    /// The narrowest the column gets to fit the chat: a short cell on one line (its header may
    /// wrap), a short line of a longer text. Short of that the table scrolls.
    pub min: Pixels,
    /// The narrowest it gets once the table scrolls anyway: its header on one line too, and a
    /// comfortable line of a longer text.
    pub roomy: Pixels,
    /// Room for the column's longest cell on one line.
    pub max: Pixels,
    /// Every cell is a number, an amount, a share or a time, so cells line up on the right.
    pub numeric: bool,
    /// Every cell is one word (`claude-opus-5-5`), so none wraps, not even at a hyphen.
    pub one_word: bool,
}

/// Space between two columns' text, split over the two cells.
const CELL_GAP: f32 = 16.0;
/// Space above and below a cell's text.
pub const TABLE_CELL_INSET: Pixels = px(6.0);
/// The widest a column grows before its cells wrap: about seventy characters.
const MAX_COLUMN: f32 = 480.0;
/// The tightest a text wraps to fit the chat: about twenty-five characters.
const TIGHT_COLUMN: f32 = 200.0;
/// The tightest it wraps in a table that scrolls: about forty characters.
const ROOMY_COLUMN: f32 = 280.0;
/// The longest a single word (a path, an address) may hold its column open before it breaks.
const MAX_WORD: f32 = 320.0;
/// Headers are semibold, a little wider than body text.
const HEADER_WIDTH: f32 = 1.05;
/// How far the fade at a cut-off side reaches in.
const EDGE_FADE: Pixels = px(28.0);
/// Room a scrollbar takes beside what it scrolls.
const SCROLLBAR_ROOM: Pixels = px(14.0);

/// Space between a table's buttons.
const BUTTON_GAP: Pixels = px(4.0);
/// One of a table's buttons and the space before it.
const BUTTON_ROOM: Pixels = px(24.0);
/// What the dialog around a whole table takes from the window: its margins, padding and title.
const VIEW_FRAME: gpui::Size<Pixels> = gpui::size(px(90.0), px(168.0));
/// The dialog's own padding and edge on both sides of the table.
const VIEW_PADDING: Pixels = px(42.0);

/// A table's cells, header first.
pub type TableCells = (Vec<AnyElement>, Vec<Vec<AnyElement>>);

/// A table's contents as text, header first: tabs between cells and a line per row, so it
/// pastes into a spreadsheet as cells. Rows may be ragged.
pub fn table_text(headers: &[String], rows: &[Vec<String>]) -> String {
    let line = |cells: &[String]| {
        (0..headers.len())
            .map(|ix| {
                cells
                    .get(ix)
                    .map(|cell| cell.replace(['\t', '\r', '\n'], " "))
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join("\t")
    };
    std::iter::once(line(headers))
        .chain(rows.iter().map(|row| line(row)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Sizes each column of a table from its header and cell text (Markdown markers left out), so a
/// short column stays narrow and a long one takes the rest. Rows may be ragged.
pub fn table_columns(headers: &[String], rows: &[Vec<String>]) -> Vec<TableColumn> {
    let size = f32::from(TYPE_SECONDARY);
    let count = rows.iter().map(Vec::len).fold(headers.len(), usize::max);
    (0..count)
        .map(|col| {
            let header = headers.get(col).map(|h| plain_text(h)).unwrap_or_default();
            let cells: Vec<String> = rows
                .iter()
                .filter_map(|row| row.get(col))
                .map(|cell| plain_text(cell))
                .collect();
            let ems = |measure: fn(&str) -> f32| {
                cells.iter().map(|cell| measure(cell)).fold(0.0, f32::max)
            };
            let longest_word =
                |text: &str| text.split_whitespace().map(text_ems).fold(0.0, f32::max);
            let room = |ems: f32| ems * size + CELL_GAP;
            let word = room(ems(longest_word).max(longest_word(&header) * HEADER_WIDTH));
            let cell = room(ems(text_ems));
            let line = cell.max(room(text_ems(&header) * HEADER_WIDTH));
            let max = line.min(MAX_COLUMN);
            // A word may hold the column open, up to a point; past that it breaks.
            let word_held = word.min(MAX_WORD);
            let min = cell.min(TIGHT_COLUMN).max(word_held).min(max);
            let roomy = max.min(ROOMY_COLUMN.max(word_held));
            let filled: Vec<&String> = cells.iter().filter(|cell| !cell.is_empty()).collect();
            TableColumn {
                min: px(min.ceil()),
                roomy: px(roomy.ceil()),
                max: px(max.ceil()),
                numeric: !filled.is_empty() && filled.iter().all(|cell| is_numeric(cell)),
                one_word: line <= word && line <= max,
            }
        })
        .collect()
}

/// How wide a text runs in the interface font, in ems: an estimate per kind of glyph that errs
/// a little wide, so a cell sized by it keeps its one line.
fn text_ems(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' => 0.27,
            ' ' | '.' | ',' | ':' | ';' | '\'' | '!' => 0.3,
            'f' | 'r' | 't' | '(' | ')' | '|' | '/' | '\\' | '"' => 0.38,
            '-' | '_' => 0.46,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.95,
            '\u{0300}'..='\u{036f}' => 0.0,
            c if c.is_uppercase() => 0.72,
            c if c.is_ascii_digit() => 0.63,
            // Arrows, CJK, emoji.
            c if c as u32 > 0x2010 => 1.0,
            _ => 0.6,
        })
        .sum()
}

/// A table of `columns` (from [`table_columns`]): a header row ruled off from the rows under it,
/// a hairline between rows, the first column's text on the prose edge. It is as wide as its
/// columns need, up to the chat's width, then scrolls sideways once its text would wrap too
/// tightly. Cells take their text size and colour from the table; pass each cell's content.
pub fn data_table(
    id: impl Into<ElementId>,
    columns: &[TableColumn],
    header: Vec<AnyElement>,
    rows: Vec<Vec<AnyElement>>,
    rush: &RushTheme,
) -> DataTable {
    DataTable {
        id: id.into(),
        columns: columns.to_vec(),
        header,
        rows,
        button: None,
        whole: None,
        text: None,
        surface: None,
        rush: *rush,
    }
}

/// See [`data_table`].
#[derive(IntoElement)]
pub struct DataTable {
    id: ElementId,
    columns: Vec<TableColumn>,
    header: Vec<AnyElement>,
    rows: Vec<Vec<AnyElement>>,
    /// The caller's own button, before the table's.
    button: Option<AnyElement>,
    /// Draws the cells again for the dialog that shows the whole table.
    whole: Option<Rc<dyn Fn() -> TableCells>>,
    /// What the copy button puts on the clipboard.
    text: Option<Rc<dyn Fn() -> String>>,
    /// `None` on the page, whose message row tints under the pointer.
    surface: Option<Hsla>,
    rush: RushTheme,
}

/// What a table keeps between frames: how far it is scrolled, how wide a part of it shows, and
/// how much more there is.
#[derive(Default)]
struct TableScroll {
    handle: ScrollHandle,
    shown: Pixels,
    room: gpui::Point<Pixels>,
}

/// Whether a part scrolled sideways by `offset` (0 at rest, negative once scrolled) out of
/// `room` holds more on its left and on its right.
pub(super) fn more_beside(offset: Pixels, room: Pixels) -> (bool, bool) {
    let scrolled = -offset;
    (scrolled >= px(1.0), room - scrolled >= px(1.0))
}

impl DataTable {
    /// What the table sits on, for its fade; the page unless said otherwise.
    pub fn on(mut self, surface: Hsla) -> Self {
        self.surface = Some(surface);
        self
    }

    /// Puts a button of the caller's (a [`corner_icon`]) before the table's own.
    pub fn button(mut self, button: impl IntoElement) -> Self {
        self.button = Some(button.into_any_element());
        self
    }

    /// Lets a table that does not fit open whole in a dialog, from a button at its top right.
    /// `cells` draws its cells again there.
    pub fn viewable(mut self, cells: impl Fn() -> TableCells + 'static) -> Self {
        self.whole = Some(Rc::new(cells));
        self
    }

    /// Lets the table be copied from a button at its top right, here and in its dialog. `text`
    /// is what the button copies (see [`table_text`]).
    pub fn copyable(mut self, text: impl Fn() -> String + 'static) -> Self {
        self.text = Some(Rc::new(text));
        self
    }

    /// Room for every column at its widest: the table's own width while the chat has it.
    pub(super) fn width(&self) -> Pixels {
        self.columns.iter().map(|col| col.max).sum()
    }
}

/// One cell's box. Each column starts at its widest. Short of room, columns give it up in
/// proportion to the cube of what they could lose, so the longest text wraps first.
fn cell(columns: &[TableColumn], roomy: bool, ix: usize) -> Div {
    let col = columns.get(ix).copied().unwrap_or(TableColumn {
        min: px(CELL_GAP),
        roomy: px(CELL_GAP),
        max: px(CELL_GAP),
        numeric: false,
        one_word: false,
    });
    let least = if roomy { col.roomy } else { col.min };
    let mut cell = div()
        .flex_basis(col.max)
        .flex_grow_0()
        .min_w(least)
        .py(TABLE_CELL_INSET)
        .when(ix > 0, |d| d.pl(px(CELL_GAP / 2.0)))
        .when(ix + 1 < columns.len(), |d| d.pr(px(CELL_GAP / 2.0)))
        .when(col.numeric, |d| d.text_right())
        .when(col.one_word, |d| d.whitespace_nowrap());
    let room = f32::from(col.max) - f32::from(least);
    cell.style().flex_shrink = Some(room.powi(3) / f32::from(col.max).max(1.0));
    cell
}

/// A row's cells side by side.
fn cells(columns: &[TableColumn], roomy: bool, content: Vec<AnyElement>) -> Vec<Div> {
    content
        .into_iter()
        .enumerate()
        .map(|(ix, content)| cell(columns, roomy, ix).child(content))
        .collect()
}

/// The header row, ruled off from the rows under it.
fn header_row(
    columns: &[TableColumn],
    roomy: bool,
    content: Vec<AnyElement>,
    rush: &RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .items_end()
        .border_b_1()
        .border_color(rush.border_strong)
        .font_weight(FontWeight::SEMIBOLD)
        .children(cells(columns, roomy, content))
}

/// The rows under the header, with a hairline between them.
fn body_rows(
    columns: &[TableColumn],
    roomy: bool,
    rows: Vec<Vec<AnyElement>>,
    rush: &RushTheme,
) -> Vec<Div> {
    rows.into_iter()
        .enumerate()
        .map(|(ix, content)| {
            h_flex()
                .w_full()
                .items_start()
                .when(ix > 0, |r| r.border_t_1().border_color(rush.hair))
                .children(cells(columns, roomy, content))
        })
        .collect()
}

/// Paints `d` with what the table sits on, through `paint`: `surface`, or the page and the tint
/// it takes under the pointer.
fn on_surface(
    d: Div,
    surface: Option<Hsla>,
    rush: &RushTheme,
    paint: impl Fn(Hsla) -> gpui::Background,
) -> Div {
    let hovered = paint(rush.canvas.blend(rush.message_hover()));
    d.bg(paint(surface.unwrap_or(rush.canvas)))
        .when(surface.is_none(), |d| {
            d.group_hover(MESSAGE_GROUP, move |s| s.bg(hovered))
        })
}

/// A fade towards the side that holds more.
fn fade(left: bool, surface: Option<Hsla>, rush: &RushTheme) -> Div {
    #[allow(clippy::disallowed_methods)] // The table's own fade; pages take it from here.
    let over = |surface: Hsla| {
        gpui::linear_gradient(
            if left { 90.0 } else { 270.0 },
            gpui::linear_color_stop(surface, 0.0),
            gpui::linear_color_stop(surface.opacity(0.0), 1.0),
        )
    };
    on_surface(div().w(EDGE_FADE), surface, rush, over)
}

/// [`fade`], laid over a table's side above its scrollbar.
fn side_fade(left: bool, surface: Option<Hsla>, rush: &RushTheme) -> Div {
    fade(left, surface, rush)
        .absolute()
        .top_0()
        .bottom(SCROLLBAR_ROOM)
        .map(|d| if left { d.left_0() } else { d.right_0() })
        .debug_selector(move || format!("table-more-{}", if left { "left" } else { "right" }))
}

/// The button that copies a table, which shows a check for a moment once it has.
fn copy_button(id: impl Into<ElementId>, text: Rc<dyn Fn() -> String>) -> Clipboard {
    Clipboard::new(id)
        .value_fn(move |_, _| text().into())
        .tooltip("Copy table")
        .accessibility_label("Copy table")
}

/// Keeps `state` up to date once its scrolling part has been laid out, and draws again when the
/// room to scroll or the part that shows has changed.
fn measure(
    state: gpui::Entity<TableScroll>,
) -> impl Fn(Vec<gpui::Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    move |bounds, window, cx| {
        let changed = state.update(cx, |scroll, _| {
            let shown = bounds.first().map_or(px(0.0), |b| b.size.width);
            let room = scroll.handle.max_offset();
            let moved = |a: Pixels, b: Pixels| (a - b).abs() >= px(1.0);
            let changed = moved(scroll.shown, shown)
                || moved(scroll.room.x, room.x)
                || moved(scroll.room.y, room.y);
            scroll.shown = shown;
            scroll.room = room;
            changed
        });
        if changed {
            let state = state.clone();
            window.on_next_frame(move |_, cx| state.update(cx, |_, cx| cx.notify()));
        }
    }
}

impl RenderOnce for DataTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let surface = self.surface;
        let widest = self.width();
        let state = window.use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| {
            TableScroll::default()
        });
        let (handle, shown, room) = {
            let scroll = state.read(cx);
            (scroll.handle.clone(), scroll.shown, scroll.room.x)
        };
        // Fit the chat while that leaves readable columns; past that, scroll, and open them up.
        // Rows end short of the table's edge, so its buttons never hide the last column.
        let room_for = |buttons: usize| match buttons {
            0 => px(0.0),
            buttons => BUTTON_ROOM * buttons as f32 + BUTTON_GAP,
        };
        let always = usize::from(self.text.is_some()) + usize::from(self.button.is_some());
        let least: Pixels = self.columns.iter().map(|col| col.min).sum();
        let roomy = shown > px(0.0) && least + room_for(always) > shown;
        let whole = self.whole.filter(|_| roomy);
        let end = room_for(always + usize::from(whole.is_some()));
        let least = end
            + if roomy {
                self.columns.iter().map(|col| col.roomy).sum()
            } else {
                least
            };
        let width = widest + end;
        let (more_left, more_right) = more_beside(handle.offset().x, room);

        let copy = self.text.clone().map(|text| {
            div()
                .debug_selector(|| "table-copy".into())
                .child(copy_button((self.id.clone(), "copy"), text))
        });
        let view = whole.map(|cells| {
            let columns = self.columns.clone();
            let text = self.text.clone();
            div().debug_selector(|| "table-view".into()).child(
                corner_icon(
                    (self.id.clone(), "view"),
                    gpui_kit_assets::IconName::Maximize2,
                    "View full table",
                )
                .on_click(move |_, window, cx| {
                    view_table(columns.clone(), cells.clone(), text.clone(), window, cx);
                }),
            )
        });
        let buttons = (end > px(0.0)).then(|| {
            h_flex()
                .absolute()
                .top_0()
                .right_0()
                .h(line_height(TYPE_SECONDARY) + TABLE_CELL_INSET * 2.0)
                .when(more_right, |d| {
                    d.child(fade(false, surface, &rush).h_full())
                })
                .child(
                    on_surface(h_flex(), surface, &rush, Into::into)
                        .h_full()
                        .w(end)
                        .justify_end()
                        .gap(BUTTON_GAP)
                        .children(self.button)
                        .children(copy)
                        .children(view),
                )
        });

        // The box is as wide as its text, so whatever sits beside the table sits next to it.
        div()
            .relative()
            .w(width)
            .max_w_full()
            .min_w_0()
            .on_children_prepainted(measure(state))
            .child(
                div()
                    .id(self.id.clone())
                    .w_full()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&handle)
                    .when(roomy, |d| d.pb(SCROLLBAR_ROOM))
                    .child(
                        v_flex()
                            .w(width)
                            .max_w_full()
                            .min_w(least)
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(header_row(&self.columns, roomy, self.header, &rush).pr(end))
                            .children(
                                body_rows(&self.columns, roomy, self.rows, &rush)
                                    .into_iter()
                                    .map(|row| row.pr(end)),
                            ),
                    ),
            )
            .when(more_left, |d| d.child(side_fade(true, surface, &rush)))
            .when(more_right, |d| d.child(side_fade(false, surface, &rush)))
            // Always shown, so the table tells it scrolls sideways before anyone tries.
            .when(roomy, |d| {
                d.child(
                    div().absolute().inset_0().child(
                        Scrollbar::horizontal(&handle)
                            .id((self.id.clone(), "scrollbar"))
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
                )
            })
            .children(buttons)
    }
}

/// Opens a whole table in a dialog as large as the table needs and the window allows.
fn view_table(
    columns: Vec<TableColumn>,
    cells: Rc<dyn Fn() -> TableCells>,
    text: Option<Rc<dyn Fn() -> String>>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let rush = *cx.rush_theme();
        let (header, rows) = cells();
        let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        let size = format!(
            "{}, {}",
            count(rows.len(), "row"),
            count(columns.len(), "column")
        );
        let room = window.viewport_size() - VIEW_FRAME;
        // Rows too many for the window scroll down, with a scrollbar beside them.
        let row = line_height(TYPE_SECONDARY) + TABLE_CELL_INSET * 2.0;
        let tall = row * rows.len() as f32 > room.height;
        let needed = columns.iter().map(|col| col.max).sum::<Pixels>()
            + if tall { SCROLLBAR_ROOM } else { px(0.0) };
        let width = needed.max(DIALOG_WIDTH_MD - VIEW_PADDING).min(room.width);
        titled(
            dialog_frame(dialog, DialogWidth::Viewer(width + VIEW_PADDING), cx),
            h_flex().gap_2().child(dialog_title(size)).children(
                text.clone()
                    .map(|text| copy_button("whole-table-copy", text)),
            ),
        )
        .child(WholeTable {
            columns: columns.clone(),
            header,
            rows,
            room: gpui::size(width, room.height),
            rush,
        })
    });
}

/// A table in its own dialog: its header stays put while the rows scroll both ways under it.
#[derive(IntoElement)]
struct WholeTable {
    columns: Vec<TableColumn>,
    header: Vec<AnyElement>,
    rows: Vec<Vec<AnyElement>>,
    room: gpui::Size<Pixels>,
    rush: RushTheme,
}

impl RenderOnce for WholeTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let state = window.use_keyed_state("whole-table-scroll", cx, |_, _| TableScroll::default());
        let (handle, room) = {
            let scroll = state.read(cx);
            (scroll.handle.clone(), scroll.room)
        };
        let (more_left, more_right) = more_beside(handle.offset().x, room.x);
        let sum =
            |width: fn(&TableColumn) -> Pixels| self.columns.iter().map(width).sum::<Pixels>();
        // Both scrollbars sit beside the rows, never over them.
        let tall = room.y >= px(1.0);
        let beside = if tall { SCROLLBAR_ROOM } else { px(0.0) };
        let shown = self.room.width - beside;
        // Every column at its widest when they fit; else as narrow as reads well, then sideways.
        let width = shown.max(sum(|col| col.roomy)).min(sum(|col| col.max));
        let wide = width > shown;
        let under = if wide { SCROLLBAR_ROOM } else { px(0.0) };
        let surface = Some(rush.raised);

        let header = div().w_full().overflow_hidden().child(
            header_row(&self.columns, true, self.header, &rush)
                .w(width)
                .relative()
                .left(handle.offset().x),
        );
        let body = div()
            .id("whole-table")
            .debug_selector(|| "whole-table".into())
            .w_full()
            .max_h(self.room.height - under)
            .overflow_scroll()
            .track_scroll(&handle)
            .child(
                v_flex()
                    .w(width)
                    .children(body_rows(&self.columns, true, self.rows, &rush)),
            );
        let scrollbar = |bar: Scrollbar| {
            bar.mode(ScrollbarMode::Always)
                .viewport_from_layout()
                .into_any_element()
        };
        v_flex()
            .w_full()
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(header)
                            .child(
                                div()
                                    .w_full()
                                    .on_children_prepainted(measure(state))
                                    .child(body),
                            )
                            .when(more_left, |d| {
                                d.child(side_fade(true, surface, &rush).bottom_0())
                            })
                            .when(more_right, |d| {
                                d.child(side_fade(false, surface, &rush).bottom_0())
                            }),
                    )
                    .when(tall, |d| {
                        d.child(
                            div()
                                .relative()
                                .w(SCROLLBAR_ROOM)
                                .flex_none()
                                .child(scrollbar(
                                    Scrollbar::vertical(&handle).id("whole-table-down"),
                                )),
                        )
                    }),
            )
            .when(wide, |d| {
                d.child(div().relative().w(shown).h(SCROLLBAR_ROOM).child(scrollbar(
                    Scrollbar::horizontal(&handle).id("whole-table-sideways"),
                )))
            })
    }
}

/// A cell's text as it reads: a link's label for the link, without emphasis or code markers.
fn plain_text(cell: &str) -> String {
    let mut out = String::with_capacity(cell.len());
    let mut rest = cell;
    while let Some(start) = rest.find("](") {
        let Some(close) = rest[start..].find(')') else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + close + 1..];
    }
    out.push_str(rest);
    out.chars()
        .filter(|c| !matches!(c, '*' | '`' | '[' | ']' | '~'))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A number with an optional sign, currency and short unit: `$4.21`, `-12%`, `128K`, `05:20`,
/// `1,450 ms`.
fn is_numeric(cell: &str) -> bool {
    let body = cell
        .trim()
        .trim_start_matches(['+', '-', '−', '~', '≈'])
        .trim_start_matches(['$', '€', '£', '¥', '₫'])
        .trim();
    let digits_end = body
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || matches!(c, ',' | '.' | ':' | '/' | ' ')))
        .map_or(body.len(), |(at, _)| at);
    let (number, unit) = body.split_at(digits_end);
    let unit = unit.trim();
    number.chars().any(|c| c.is_ascii_digit())
        && (unit.is_empty()
            || unit == "%"
            || (unit.chars().count() <= 3 && unit.chars().all(char::is_alphabetic)))
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use gpui::{
        AppContext as _, Context, Render, ScrollDelta, ScrollEvent, TestAppContext,
        VisualTestContext, point,
    };

    use gpui_component::Root;

    use super::*;

    /// A table with two long columns, in a chat this wide.
    struct Probe(f32);

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let headers = ["Cách chạy", "Phù hợp khi", "Rủi ro"]
                .map(String::from)
                .to_vec();
            let text = "Muốn chạy liên tục mà không phải tự quản một máy riêng cho việc đó";
            let rows = vec![["Railway", text, text].map(String::from).to_vec(); 60];
            let columns = table_columns(&headers, &rows);
            let cells = move || {
                let draw = |row: &Vec<String>| {
                    row.iter()
                        .map(|cell| div().child(cell.clone()).into_any_element())
                        .collect::<Vec<_>>()
                };
                (draw(&headers), rows.iter().map(draw).collect())
            };
            let (header, body) = cells();
            let table = data_table("probe", &columns, header, body, &RushTheme::light())
                .viewable(cells)
                .copyable(|| "the contents".to_owned());
            div().w(px(self.0)).child(table)
        }
    }

    // Failure cases: a cut-off table gives no sign that it goes on, the sign stays on a side
    // with nothing more, or the table grows past the chat instead of scrolling.
    #[gpui::test]
    fn a_table_wider_than_the_chat_scrolls_and_says_so(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| Probe(400.0));
        let more = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            (
                cx.debug_bounds("table-more-left").is_some(),
                cx.debug_bounds("table-more-right"),
            )
        };
        let (left, right) = more(cx);
        assert!(!left, "nothing is hidden on the left yet");
        let right = right.expect("the right side goes on");
        assert_eq!(
            right.right(),
            px(400.0),
            "the table stops at the chat's edge"
        );

        let scroll = |cx: &mut VisualTestContext, x: f32| {
            cx.simulate_event(ScrollEvent {
                position: point(px(100.0), px(20.0)),
                delta: ScrollDelta::Pixels(point(px(x), px(0.0))),
                ..Default::default()
            });
            let (left, right) = more(cx);
            (left, right.is_some())
        };
        assert_eq!(scroll(cx, -40.0), (true, true));
        assert_eq!(scroll(cx, -4000.0), (true, false));
        assert_eq!(scroll(cx, 4000.0), (false, true));
    }

    // Failure cases: a table that fits still offers to open, a button does nothing or covers
    // another, or the whole table opens past the window with no way to reach the rest of it.
    #[gpui::test]
    fn only_a_cut_off_table_opens_whole_and_within_the_window(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let probe = cx.new(|_| Probe(1000.0));
        let (_, cx) = cx.add_window_view(|window, cx| Root::new(probe.clone(), window, cx));
        let draw = |cx: &mut VisualTestContext| {
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update(|window, _| window.refresh());
            }
            cx.run_until_parked();
        };
        cx.simulate_resize(gpui::size(px(1200.0), px(700.0)));
        draw(cx);
        assert!(
            cx.debug_bounds("table-view").is_none(),
            "nothing is hidden, so there is nothing to open"
        );
        let copy = cx.debug_bounds("table-copy").expect("any table copies");
        cx.simulate_click(copy.center(), Default::default());
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some("the contents"));

        probe.update(cx, |probe, cx| {
            probe.0 = 400.0;
            cx.notify();
        });
        draw(cx);
        let button = cx.debug_bounds("table-view").expect("the table is cut off");
        assert_eq!(button.right(), px(400.0), "it sits at the top right");
        let copy = cx.debug_bounds("table-copy").expect("it still copies");
        assert!(copy.right() < button.left(), "the two sit side by side");
        cx.simulate_click(button.center(), Default::default());
        draw(cx);
        let whole = cx.debug_bounds("whole-table").expect("the table opened");
        assert!(whole.size.width > px(1000.0), "every column has its room");
        assert!(whole.bottom() < px(700.0), "its end is inside the window");
        assert!(whole.top() > px(0.0));
    }
}
