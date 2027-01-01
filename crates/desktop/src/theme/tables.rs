//! The one table for a grid of data in a chat: a Markdown table in a bot's reply, a widget's
//! table, a CSV or JSON list of records. It is drawn as macOS draws its own: small, quiet column
//! headings over a hairline, and every other row on a band that leads the eye across. It sits open
//! on the page like the prose around it, its text on the prose's edge, its columns take the room
//! their content needs, numbers line up on the right, and text never wraps into a sliver. A table that would need slivers to fit the chat opens up
//! and scrolls sideways instead: it fades out on the side that holds more and shows a scrollbar
//! under its last row. At its top right, one button copies its contents and, on a table that is
//! cut off, another opens it whole in a dialog.

use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, RenderOnce, StatefulInteractiveElement as _, Styled,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, WindowExt as _,
    clipboard::Clipboard,
    h_flex,
    scroll::{Scrollbar, ScrollbarMode},
    v_flex,
};

use super::menu::{DropdownMenu as _, Menu, MenuButton};
use super::sideways::{
    SCROLLBAR_ROOM, SideScroll, Sideways, fade, measure, more_beside, on_surface, side_fade,
};
use super::{
    ActiveRushTheme as _, DIALOG_WIDTH_MD, DialogWidth, ICON_SM, RADIUS_SM, RushTheme,
    TYPE_EYEBROW, TYPE_SECONDARY, TypeScale as _, corner_icon, dialog_frame, dialog_title,
    line_height, titled,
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
    /// Every cell is a number, an amount, a share or a time, so cells line up on the right. Never
    /// the first column, whose text is on the prose's edge.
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
/// Column headings are a step smaller than the rows, as macOS sets them.
const HEADER_TEXT: Pixels = TYPE_EYEBROW;
/// Headings are medium, a little wider than body text.
const HEADER_WIDTH: f32 = 1.05;
/// How far a row's band reaches past its text on both sides, so the text keeps the prose's edge.
const BAND_REACH: Pixels = px(8.0);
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

type TableMenu = Rc<dyn Fn(Menu, &mut Window, &mut App) -> Menu>;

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
            let heading = |ems: f32| ems * f32::from(HEADER_TEXT) * HEADER_WIDTH + CELL_GAP;
            let word = room(ems(longest_word)).max(heading(longest_word(&header)));
            let cell = room(ems(text_ems));
            let line = cell.max(heading(text_ems(&header)));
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
                numeric: col > 0
                    && !filled.is_empty()
                    && filled.iter().all(|cell| is_numeric(cell)),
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

/// A table of `columns` (from [`table_columns`]): column headings ruled off from the rows under
/// them, every other row on a band, the first column's text on the prose edge. It is as wide as its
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
        menu: None,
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
    /// Actions menu shown from a `⋯` button at the table's top right.
    menu: Option<TableMenu>,
    /// `None` on the page, whose message row tints under the pointer.
    surface: Option<Hsla>,
    rush: RushTheme,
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

    /// Lets the table open its actions from a `⋯` button at its top right, here and in its dialog
    /// (replacing [`Self::copyable`] when both are set).
    pub fn menu(mut self, build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static) -> Self {
        self.menu = Some(Rc::new(build));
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
        .when(col.numeric, |d| d.text_right().tabular_nums())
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

/// The height of a heading of one line.
fn header_height() -> Pixels {
    line_height(HEADER_TEXT) + TABLE_CELL_INSET * 2.0
}

/// The column headings, ruled off from the rows under them.
fn header_row(
    columns: &[TableColumn],
    roomy: bool,
    content: Vec<AnyElement>,
    rush: &RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .px(BAND_REACH)
        .items_end()
        .border_b_1()
        .border_color(rush.hair)
        .type_size(HEADER_TEXT)
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text_muted)
        .children(cells(columns, roomy, content))
}

/// The rows under the headings, every other one on a band.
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
                .px(BAND_REACH)
                .items_start()
                .rounded(RADIUS_SM)
                .when(ix % 2 == 1, |r| r.bg(rush.row_band()))
                .children(cells(columns, roomy, content))
        })
        .collect()
}

/// What a [`sort_heading`] adds to its name, for [`table_columns`] to keep room for.
pub const SORT_MARK_ROOM: &str = " ▲";

/// A column heading that sorts its table: `sorted` is the way the rows run now, up or down, or
/// `None` while another column orders them. Its chevron takes the room kept for it
/// ([`SORT_MARK_ROOM`]), on the side the column does not line up on, so sorting moves neither a
/// column nor its name. The caller adds the click.
pub fn sort_heading(
    id: impl Into<ElementId>,
    name: impl Into<gpui::SharedString>,
    sorted: Option<bool>,
    column: TableColumn,
    rush: &RushTheme,
) -> gpui::Stateful<Div> {
    let ink = rush.text;
    let mark = sorted.map(|up| {
        Icon::new(if up {
            gpui_kit_assets::IconName::ChevronUp
        } else {
            gpui_kit_assets::IconName::ChevronDown
        })
        .size(ICON_SM)
        .flex_shrink_0()
    });
    h_flex()
        .id(id)
        .cursor_pointer()
        .gap(px(2.0))
        .when(column.numeric, |d| d.flex_row_reverse())
        .hover(move |s| s.text_color(ink))
        .when(sorted.is_some(), |d| d.text_color(ink))
        .child(div().min_w_0().child(name.into()))
        .children(mark)
}

/// The button that copies a table, which shows a check for a moment once it has.
fn copy_button(id: impl Into<ElementId>, text: Rc<dyn Fn() -> String>) -> Clipboard {
    Clipboard::new(id)
        .value_fn(move |_, _| text().into())
        .tooltip("Copy table")
        .accessibility_label("Copy table")
}

/// The `⋯` button that opens a table's actions menu.
fn table_menu_button(id: impl Into<ElementId>, build: TableMenu) -> MenuButton {
    corner_icon(id, gpui_kit_assets::IconName::Ellipsis, "Table actions")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
            build(menu.min_w(px(176.0)), window, cx)
        })
}

impl RenderOnce for DataTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let surface = self.surface;
        let widest = self.width();
        let sideways = Sideways::new(self.id.clone(), window, cx);
        // Fit the chat while that leaves readable columns; past that, scroll, and open them up.
        // Rows end short of the table's edge, so its buttons never hide the last column.
        let room_for = |buttons: usize| match buttons {
            0 => px(0.0),
            buttons => BUTTON_ROOM * buttons as f32 + BUTTON_GAP,
        };
        let has_action = self.menu.is_some() || self.text.is_some();
        let always = usize::from(has_action) + usize::from(self.button.is_some());
        let least: Pixels = self.columns.iter().map(|col| col.min).sum();
        let roomy = sideways
            .shown()
            .is_some_and(|shown| least + room_for(always) + BAND_REACH * 2.0 > shown);
        let whole = self.whole.filter(|_| roomy);
        let end = room_for(always + usize::from(whole.is_some()));
        let least = end
            + BAND_REACH * 2.0
            + if roomy {
                self.columns.iter().map(|col| col.roomy).sum()
            } else {
                least
            };
        let width = widest + end + BAND_REACH * 2.0;
        let primary = if let Some(menu) = self.menu.clone() {
            Some(
                div()
                    .debug_selector(|| "table-menu".into())
                    .child(table_menu_button((self.id.clone(), "menu"), menu))
                    .into_any_element(),
            )
        } else {
            self.text.clone().map(|text| {
                div()
                    .debug_selector(|| "table-copy".into())
                    .child(copy_button((self.id.clone(), "copy"), text))
                    .into_any_element()
            })
        };
        let view = whole.map(|cells| {
            let columns = self.columns.clone();
            let text = self.text.clone();
            let menu = self.menu.clone();
            div().debug_selector(|| "table-view".into()).child(
                corner_icon(
                    (self.id.clone(), "view"),
                    gpui_kit_assets::IconName::Maximize2,
                    "View full table",
                )
                .on_click(move |_, window, cx| {
                    view_table(
                        columns.clone(),
                        cells.clone(),
                        text.clone(),
                        menu.clone(),
                        window,
                        cx,
                    );
                }),
            )
        });
        let buttons = (end > px(0.0)).then(|| {
            h_flex()
                .absolute()
                .top_0()
                .right_0()
                .h(header_height())
                .when(sideways.more_right(), |d| {
                    d.child(fade(false, surface, &rush).h_full())
                })
                .child(
                    on_surface(h_flex(), surface, &rush, Into::into)
                        .h_full()
                        .w(end)
                        .justify_end()
                        .gap(BUTTON_GAP)
                        .children(self.button)
                        .children(primary)
                        .children(view),
                )
        });

        let content = v_flex()
            .w(width)
            .max_w_full()
            .min_w(least)
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .child(header_row(&self.columns, roomy, self.header, &rush).pr(end + BAND_REACH))
            .children(
                body_rows(&self.columns, roomy, self.rows, &rush)
                    .into_iter()
                    .map(|row| row.pr(end + BAND_REACH)),
            );
        // The bands start a little before the prose, so the text in them starts where it does.
        h_flex().w_full().items_start().child(
            sideways
                .show(content, roomy, surface, &rush)
                .ml(-BAND_REACH)
                .flex_1()
                .max_w(width)
                .children(buttons),
        )
    }
}

/// Opens a whole table in a dialog as large as the table needs and the window allows.
fn view_table(
    columns: Vec<TableColumn>,
    cells: Rc<dyn Fn() -> TableCells>,
    text: Option<Rc<dyn Fn() -> String>>,
    menu: Option<TableMenu>,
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
        let action = if let Some(menu) = menu.clone() {
            Some(
                div()
                    .debug_selector(|| "whole-table-menu".into())
                    .child(table_menu_button("whole-table-menu", menu))
                    .into_any_element(),
            )
        } else {
            text.clone()
                .map(|text| copy_button("whole-table-copy", text).into_any_element())
        };
        titled(
            dialog_frame(dialog, DialogWidth::Viewer(width + VIEW_PADDING), cx),
            h_flex().gap_2().child(dialog_title(size)).children(action),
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
        let state = window.use_keyed_state("whole-table-scroll", cx, |_, _| SideScroll::default());
        let (handle, room) = {
            let scroll = state.read(cx);
            (scroll.handle.clone(), scroll.room)
        };
        let (more_left, more_right) = more_beside(handle.offset().x, room.x);
        let sum = |width: fn(&TableColumn) -> Pixels| {
            self.columns.iter().map(width).sum::<Pixels>() + BAND_REACH * 2.0
        };
        // Both scrollbars sit beside the rows, never over them.
        let tall = room.y >= px(1.0);
        let beside = if tall { SCROLLBAR_ROOM } else { px(0.0) };
        let shown = self.room.width + BAND_REACH * 2.0 - beside;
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
        // As in the chat, the bands reach past the text, which starts under the dialog's title.
        v_flex()
            .ml(-BAND_REACH)
            .w(shown + beside)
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
    fn data_table_scrolls_horizontally_and_toggles_edge_indicators(cx: &mut TestAppContext) {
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
                cx.debug_bounds("more-left").is_some(),
                cx.debug_bounds("more-right"),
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
    fn data_table_shows_expand_dialog_only_when_clipped(cx: &mut TestAppContext) {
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

    struct MenuProbe(f32);

    impl Render for MenuProbe {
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
            let table = data_table("menu-probe", &columns, header, body, &RushTheme::light())
                .viewable(cells)
                .copyable(|| "the contents".to_owned())
                .menu(|m, _, _| m.item(crate::theme::menu::MenuItem::new("Copy as CSV")));
            div().w(px(self.0)).child(table)
        }
    }

    #[gpui::test]
    fn table_with_menu_shows_menu_button_and_keeps_it_in_dialog(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let probe = cx.new(|_| MenuProbe(1000.0));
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
        assert!(cx.debug_bounds("table-menu").is_some());
        assert!(cx.debug_bounds("table-copy").is_none());

        probe.update(cx, |probe, cx| {
            probe.0 = 400.0;
            cx.notify();
        });
        draw(cx);
        let menu = cx
            .debug_bounds("table-menu")
            .expect("the menu button stays visible");
        let view = cx.debug_bounds("table-view").expect("the table is cut off");
        assert!(menu.right() < view.left(), "the two sit side by side");
        cx.simulate_click(view.center(), Default::default());
        draw(cx);
        assert!(cx.debug_bounds("whole-table").is_some());
        assert!(cx.debug_bounds("whole-table-menu").is_some());
    }
}
