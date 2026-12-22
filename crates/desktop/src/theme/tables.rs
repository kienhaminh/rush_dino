//! The one table for a grid of data in a chat: a Markdown table in a bot's reply, a widget's
//! table, a CSV or JSON list of records. It sits open on the page like the prose around it (no
//! frame or fill), its columns take the room their content needs, numbers line up on the right,
//! and text never wraps into a sliver. A table that would need slivers to fit the chat opens up
//! and scrolls sideways instead: it fades out on the side that holds more and shows a scrollbar
//! under its last row.

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, ScrollHandle, StatefulInteractiveElement as _, Styled,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    h_flex,
    scroll::{Scrollbar, ScrollbarMode},
    v_flex,
};

use super::{RushTheme, TYPE_SECONDARY, TypeScale as _};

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
/// Room under the last row for the scrollbar.
const SCROLLBAR_ROOM: Pixels = px(14.0);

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
    room: Pixels,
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

    /// Room for every column at its widest: the table's own width while the chat has it.
    pub(super) fn width(&self) -> Pixels {
        self.columns.iter().map(|col| col.max).sum()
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

    /// The fade over a side that holds more.
    fn fade(&self, left: bool) -> Div {
        #[allow(clippy::disallowed_methods)] // The table's own fade; pages take it from here.
        let over = move |surface: Hsla| {
            gpui::linear_gradient(
                if left { 90.0 } else { 270.0 },
                gpui::linear_color_stop(surface, 0.0),
                gpui::linear_color_stop(surface.opacity(0.0), 1.0),
            )
        };
        let page = self.rush.canvas;
        let hovered = page.blend(self.rush.message_hover());
        div()
            .absolute()
            .top_0()
            .bottom(SCROLLBAR_ROOM)
            .w(EDGE_FADE)
            .map(|d| if left { d.left_0() } else { d.right_0() })
            .debug_selector(move || format!("table-more-{}", if left { "left" } else { "right" }))
            .bg(over(self.surface.unwrap_or(page)))
            .when(self.surface.is_none(), |d| {
                d.group_hover(MESSAGE_GROUP, move |s| s.bg(over(hovered)))
            })
    }
}

impl RenderOnce for DataTable {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let width = self.width();
        let state = window.use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| {
            TableScroll::default()
        });
        let (handle, shown, room) = {
            let scroll = state.read(cx);
            (scroll.handle.clone(), scroll.shown, scroll.room)
        };
        // Fit the chat while that leaves readable columns; past that, scroll, and open them up.
        let least: Pixels = self.columns.iter().map(|col| col.min).sum();
        let roomy = shown > px(0.0) && least > shown;
        let least = if roomy {
            self.columns.iter().map(|col| col.roomy).sum()
        } else {
            least
        };
        let overflows = room >= px(1.0);
        let (more_left, more_right) = more_beside(handle.offset().x, room);

        let columns = std::mem::take(&mut self.columns);
        let row = |cells: Vec<AnyElement>| {
            cells
                .into_iter()
                .enumerate()
                .map(|(ix, content)| Self::cell(&columns, roomy, ix).child(content))
                .collect::<Vec<_>>()
        };
        let header = h_flex()
            .w_full()
            .items_end()
            .border_b_1()
            .border_color(rush.border_strong)
            .font_weight(FontWeight::SEMIBOLD)
            .children(row(std::mem::take(&mut self.header)));
        let body: Vec<Div> = std::mem::take(&mut self.rows)
            .into_iter()
            .enumerate()
            .map(|(ix, cells)| {
                h_flex()
                    .w_full()
                    .items_start()
                    .when(ix > 0, |r| r.border_t_1().border_color(rush.hair))
                    .children(row(cells))
            })
            .collect();

        // The box is as wide as its text, so whatever sits beside the table sits next to it.
        div()
            .relative()
            .w(width)
            .max_w_full()
            .min_w_0()
            .on_children_prepainted({
                let handle = handle.clone();
                move |bounds, window, cx| {
                    let shown = bounds.first().map_or(px(0.0), |b| b.size.width);
                    let room = handle.max_offset().x;
                    let changed = state.update(cx, |scroll, _| {
                        let changed = (scroll.room - room).abs() >= px(1.0)
                            || (scroll.shown - shown).abs() >= px(1.0);
                        scroll.room = room;
                        scroll.shown = shown;
                        changed
                    });
                    if changed {
                        let state = state.clone();
                        window.on_next_frame(move |_, cx| state.update(cx, |_, cx| cx.notify()));
                    }
                }
            })
            .child(
                div()
                    .id(self.id.clone())
                    .w_full()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&handle)
                    .when(overflows, |d| d.pb(SCROLLBAR_ROOM))
                    .child(
                        v_flex()
                            .w(width)
                            .max_w_full()
                            .min_w(least)
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(header)
                            .children(body),
                    ),
            )
            .when(more_left, |d| d.child(self.fade(true)))
            .when(more_right, |d| d.child(self.fade(false)))
            // Always shown, so the table tells it scrolls sideways before anyone tries.
            .when(overflows, |d| {
                d.child(
                    div().absolute().inset_0().child(
                        Scrollbar::horizontal(&handle)
                            .id((self.id.clone(), "scrollbar"))
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
                )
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
        Context, Render, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point,
    };

    use super::*;

    struct Probe;

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let headers = ["Cách chạy", "Phù hợp khi", "Rủi ro"]
                .map(String::from)
                .to_vec();
            let text = "Muốn chạy liên tục mà không phải tự quản một máy riêng cho việc đó";
            let rows = vec![["Railway", text, text].map(String::from).to_vec()];
            let columns = table_columns(&headers, &rows);
            let cells = |row: &Vec<String>| {
                row.iter()
                    .map(|cell| div().child(cell.clone()).into_any_element())
                    .collect::<Vec<_>>()
            };
            let table = data_table(
                "probe",
                &columns,
                cells(&headers),
                rows.iter().map(cells).collect(),
                &RushTheme::light(),
            );
            div().w(px(400.0)).child(table)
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
        let (_, cx) = cx.add_window_view(|_, _| Probe);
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
}
