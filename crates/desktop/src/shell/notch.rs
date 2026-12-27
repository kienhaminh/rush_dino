//! While the app sidebar is hidden, a page's `canvas` fills the whole window: the traffic lights
//! and the "Show sidebar" button sit on the page's own header row, which starts after them (see
//! [`super::row_start`]).

use gpui::{
    AnyElement, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as KitIcon;

use super::sidebar_state::notch_width;
use super::{WINDOW_HEADER_HEIGHT, lights_padding, window_drag};
use crate::app_menu::ToggleSidebar;
use crate::state::AppState;
use crate::theme::RushTheme;

/// The `canvas` a page paints its content on, flush with the app sidebar's edge or, while that is
/// hidden, with the window's. The page's header row starts at [`super::row_start`] to clear the
/// lights.
pub fn work_area(content: AnyElement, rush: RushTheme) -> AnyElement {
    div()
        .when(!rush.native_toolbar, |area| area.bg(rush.canvas))
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .child(content)
        .into_any_element()
}

/// The hidden sidebar's corner: drags the window and holds the "Show sidebar" button just
/// past the traffic lights, on the page's own background. The shell lays it over the page's
/// top left corner.
pub fn show_sidebar_notch(app_state: &Entity<AppState>, window: &Window) -> AnyElement {
    let fullscreen = super::traffic_lights_hidden(window);
    window_drag(h_flex().id("sidebar-notch"))
        .absolute()
        .top_0()
        .left_0()
        .w(notch_width(fullscreen))
        .h(WINDOW_HEADER_HEIGHT)
        .pl(lights_padding(px(12.0), px(0.0), fullscreen))
        .items_center()
        .child(super::header_glass_button(
            app_state,
            "sidebar-show",
            KitIcon::PanelLeft,
            "Show sidebar",
            |window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx),
        ))
        .into_any_element()
}

/// "Hide sidebar" in the sidebar's own header, bare on its glass. It sends the same action as
/// ⌘\, as the button that brings the sidebar back does.
pub fn hide_sidebar_button(id: &'static str) -> crate::theme::ThemeButton {
    super::header_icon_button(id, KitIcon::PanelLeft, "Hide sidebar").on_click(|_, window, cx| {
        window.dispatch_action(Box::new(ToggleSidebar), cx);
    })
}
