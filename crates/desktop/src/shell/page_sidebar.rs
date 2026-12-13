//! Page sidebars (transitional): Brain, Board, Channels, Spaces and Settings still show their
//! own sidebar on the `chrome` frame, right of the app sidebar, until a later phase moves
//! their contents into the pages' header rows. This module holds what those sidebars share.

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{Icon, h_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::AppState;
use crate::theme::{RADIUS_SM, RushTheme, icon_button};

use super::sidebar_state::NOTCH_BUTTON;

/// A 28px header icon button, like the sidebar header's and the page header rows' actions.
pub fn header_icon_button(
    id: impl Into<gpui::ElementId>,
    icon: KitIcon,
    tooltip: impl Into<SharedString>,
) -> gpui_component::button::Button {
    icon_button(id)
        .w(NOTCH_BUTTON)
        .h(NOTCH_BUTTON)
        .p_0()
        .rounded(RADIUS_SM)
        .tooltip(tooltip)
        .child(Icon::new(icon).size(px(16.0)))
}

/// The top band of a page sidebar: drags the window. While the app sidebar is hidden it keeps
/// clear of the notch.
pub fn sidebar_header(id: &'static str, state: &AppState, window: &Window) -> AnyElement {
    sidebar_header_with(id, Vec::new(), state, window)
}

/// [`sidebar_header`] with header buttons (such as the page's search) at its right end.
pub fn sidebar_header_with(
    id: &'static str,
    trailing: Vec<AnyElement>,
    state: &AppState,
    window: &Window,
) -> AnyElement {
    window_drag(h_flex().id(id))
        .w_full()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl(crate::shell::row_start(px(12.0), state, window))
        .pr_2()
        .gap(px(4.0))
        .items_center()
        .child(div().flex_1())
        .children(trailing)
        .into_any_element()
}

/// A page with its own sidebar: the sidebar on the `chrome` frame beside a `canvas` work
/// area with rounded left corners.
pub fn sidebar_page(sidebar: AnyElement, content: AnyElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .size_full()
        .child(sidebar)
        .child(
            rush.work_panel(div())
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(content),
        )
        .into_any_element()
}
