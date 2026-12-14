//! Sections of a side panel (the chat bot inspector, the Channels and Space panels): a section
//! label over the shared [`grouped_list`](crate::theme::grouped_list), like every other list.

use gpui::{AnyElement, IntoElement, ParentElement as _, SharedString, Styled as _, px};
use gpui_component::v_flex;

use crate::theme::{RADIUS_LG, RushTheme, section_label};

/// Row height inside a panel list (mock `.kv2` / `.sg`).
pub const INSPECTOR_ROW_HEIGHT: f32 = 40.0;
/// Side padding of a panel row: the 16px every grouped list row keeps
/// ([`list_row`](crate::theme::list_row), Settings groups).
pub const INSPECTOR_ROW_PAD_X: f32 = 16.0;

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

/// Rounds a row's hover fill only at the list corners it touches: the top pair on the first
/// row, the bottom pair on the last (the list's own corners don't clip it).
pub fn box_row_corners<E: gpui::Styled>(row: E, first: bool, last: bool) -> E {
    let row = if first { row.rounded_t(RADIUS_LG) } else { row };
    if last { row.rounded_b(RADIUS_LG) } else { row }
}
