//! Shared headings for flat side-panel details.

use gpui::{AnyElement, IntoElement, ParentElement as _, SharedString, Styled as _, px};
use gpui_component::v_flex;

use crate::theme::{RushTheme, detail_heading};

/// Row height inside a panel list (mock `.kv2` / `.sg`).
pub const INSPECTOR_ROW_HEIGHT: f32 = 40.0;
/// Align the heading and rows just inside the hover area.
pub const INSPECTOR_ROW_PAD_X: f32 = 2.0;

/// Heading above the first divider.
pub fn inspector_section(
    label: impl Into<SharedString>,
    body: impl IntoElement,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(detail_heading(label, &rush).px(px(INSPECTOR_ROW_PAD_X)))
        .child(body)
        .into_any_element()
}
