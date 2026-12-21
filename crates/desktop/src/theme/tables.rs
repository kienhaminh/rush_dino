//! The one table for a grid of data in a chat: a Markdown table in a bot's reply and a widget's
//! table. It sits open on the page like the prose around it (no frame or fill), its columns take
//! the room their content needs (a word never breaks while the chat has room), numbers line up on
//! the right, and a table wider than the chat scrolls sideways.

use gpui::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement as _, ParentElement as _, Pixels,
    Stateful, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};

use super::{RushTheme, TYPE_SECONDARY, TypeScale as _};

/// How much room one column takes and how its cells line up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TableColumn {
    /// Room for the column's longest word: any narrower would break words.
    pub min: Pixels,
    /// Room for the column's longest cell on one line.
    pub max: Pixels,
    /// Every cell is a number, an amount, a share or a time, so cells line up on the right.
    pub numeric: bool,
}

/// Space between two columns' text, split over the two cells.
const CELL_GAP: f32 = 16.0;
/// Space above and below a cell's text.
pub const TABLE_CELL_INSET: Pixels = px(6.0);
/// The widest a column grows before its cells wrap.
const MAX_COLUMN: f32 = 360.0;
/// A glyph's average advance as a share of the font size, to size columns before layout.
const GLYPH_SHARE: f32 = 0.53;
/// Headers are semibold, a little wider than body text.
const HEADER_WIDTH: f32 = 1.06;

/// Sizes each column of a table from its header and cell text (Markdown markers left out), so a
/// short column stays narrow and a long one takes the rest. Rows may be ragged.
pub fn table_columns(headers: &[String], rows: &[Vec<String>]) -> Vec<TableColumn> {
    let glyph = f32::from(TYPE_SECONDARY) * GLYPH_SHARE;
    let count = rows.iter().map(Vec::len).fold(headers.len(), usize::max);
    (0..count)
        .map(|col| {
            let header = headers.get(col).map(|h| plain_text(h)).unwrap_or_default();
            let cells: Vec<String> = rows
                .iter()
                .filter_map(|row| row.get(col))
                .map(|cell| plain_text(cell))
                .collect();
            let longest_word = cells
                .iter()
                .flat_map(|cell| cell.split_whitespace())
                .map(|word| word.chars().count() as f32)
                .chain(
                    header
                        .split_whitespace()
                        .map(|word| word.chars().count() as f32 * HEADER_WIDTH),
                )
                .fold(1.0, f32::max);
            let longest_cell = cells
                .iter()
                .map(|cell| cell.chars().count() as f32)
                .chain(std::iter::once(
                    header.chars().count() as f32 * HEADER_WIDTH,
                ))
                .fold(1.0, f32::max);
            let min = (longest_word * glyph + CELL_GAP).min(MAX_COLUMN);
            let max = (longest_cell * glyph + CELL_GAP).clamp(min, MAX_COLUMN.max(min));
            let filled: Vec<&String> = cells.iter().filter(|cell| !cell.is_empty()).collect();
            TableColumn {
                min: px(min),
                max: px(max),
                numeric: !filled.is_empty() && filled.iter().all(|cell| is_numeric(cell)),
            }
        })
        .collect()
}

/// A table of `columns` (from [`table_columns`]): a header row ruled off from the rows under it,
/// a hairline between rows, the first column's text on the prose edge. It is as wide as its
/// columns need, up to the chat's width, then scrolls sideways once its words no longer fit.
/// Cells take their text size and colour from the table; pass each cell's content.
pub fn data_table(
    id: impl Into<ElementId>,
    columns: &[TableColumn],
    header: Vec<AnyElement>,
    rows: Vec<Vec<AnyElement>>,
    rush: &RushTheme,
) -> Stateful<Div> {
    let least: f32 = columns.iter().map(|col| f32::from(col.min)).sum();
    let most: f32 = columns.iter().map(|col| f32::from(col.max)).sum();
    let count = columns.len();
    let cell = move |ix: usize| {
        let col = columns.get(ix).copied().unwrap_or(TableColumn {
            min: px(CELL_GAP),
            max: px(CELL_GAP),
            numeric: false,
        });
        // Each column starts at its widest. Short of room, columns give it up in proportion to
        // the cube of what they could lose, so the longest text wraps first and short columns
        // keep their one line.
        let cell = div()
            .flex_basis(col.max)
            .flex_grow_0()
            .min_w(col.min)
            .py(TABLE_CELL_INSET)
            .when(ix > 0, |d| d.pl(px(CELL_GAP / 2.0)))
            .when(ix + 1 < count, |d| d.pr(px(CELL_GAP / 2.0)))
            .when(col.numeric, |d| d.text_right());
        let room = f32::from(col.max) - f32::from(col.min);
        // A column of single words (`claude-opus-5-5`) never wraps, not even at a hyphen.
        let mut cell = cell.when(room < 1.0, |d| d.whitespace_nowrap());
        cell.style().flex_shrink = Some(room.powi(3) / f32::from(col.max).max(1.0));
        cell
    };
    let header_row = h_flex()
        .w_full()
        .items_end()
        .border_b_1()
        .border_color(rush.border_strong)
        .font_weight(FontWeight::SEMIBOLD)
        .children(
            header
                .into_iter()
                .enumerate()
                .map(|(ix, content)| cell(ix).child(content)),
        );
    let body = rows.into_iter().enumerate().map(|(row_ix, row)| {
        h_flex()
            .w_full()
            .items_start()
            .when(row_ix > 0, |r| r.border_t_1().border_color(rush.hair))
            .children(
                row.into_iter()
                    .enumerate()
                    .map(|(ix, content)| cell(ix).child(content)),
            )
    });
    // The box is as wide as its text, so whatever sits beside the table sits next to it.
    div()
        .id(id)
        .w(px(most))
        .max_w_full()
        .min_w_0()
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .child(
            v_flex()
                .w(px(most))
                .max_w_full()
                .min_w(px(least))
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text)
                .child(header_row)
                .children(body),
        )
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
