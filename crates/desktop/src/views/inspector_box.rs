//! Grouped boxes of a side panel (mock `.box`, a DESIGN_RULES exception): rows on `canvas`
//! inside a 1px `hair` ring, under a section label. The chat bot inspector and the Channels
//! page's panel use them.

use gpui::{AnyElement, Div, IntoElement, ParentElement as _, SharedString, Styled as _, px};
use gpui_component::v_flex;

use crate::theme::{RushTheme, section_label};

/// Box corner radius (mock `.box`).
pub const INSPECTOR_BOX_RADIUS: f32 = 10.0;
/// Row height inside a box (mock `.kv2` / `.sg`).
pub const INSPECTOR_ROW_HEIGHT: f32 = 40.0;
/// Rows fill their box edge to edge: their hover fill rounds only the corners it shares with
/// the box (its inner radius, inside the 1px ring), and their side padding keeps content 11px
/// in.
pub const INSPECTOR_ROW_RADIUS: f32 = INSPECTOR_BOX_RADIUS - 1.0;
pub const INSPECTOR_ROW_PAD_X: f32 = 11.0;

/// Section label (13/18 `textSubtle`, 2px inset) above its body, 6px apart.
pub fn inspector_section(
    label: impl Into<SharedString>,
    body: impl IntoElement,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(section_label(label, &rush).px(px(2.0)))
        .child(body)
        .into_any_element()
}

/// Rounds a box row's hover fill only at the box corners it touches: the top pair on the
/// first row, the bottom pair on the last.
pub fn box_row_corners<E: gpui::Styled>(row: E, first: bool, last: bool) -> E {
    let radius = px(INSPECTOR_ROW_RADIUS);
    let row = if first { row.rounded_t(radius) } else { row };
    if last { row.rounded_b(radius) } else { row }
}

/// Box: rows on `canvas` inside a 1px `hair` ring with 10px corners; rows run edge to edge and
/// show their own hover fill, not dividers.
pub fn inspector_box(rows: impl IntoIterator<Item = AnyElement>, rush: RushTheme) -> Div {
    v_flex()
        .w_full()
        .rounded(px(INSPECTOR_BOX_RADIUS))
        .border_1()
        .border_color(rush.hair)
        .bg(rush.canvas)
        .children(rows)
}
