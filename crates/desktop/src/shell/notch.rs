//! While the app sidebar is hidden, a page's `canvas` work panel fills the whole window: the
//! traffic lights and the "Show sidebar" button sit on the page's own header row, which starts
//! after them (see [`super::row_start`]).

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as KitIcon;

use super::sidebar_state::notch_width;
use super::{WINDOW_HEADER_HEIGHT, lights_padding, window_drag};
use crate::app_menu::ToggleSidebar;
use crate::state::AppState;
use crate::theme::RushTheme;

/// A page's `canvas` work panel for a page that starts at the window's left edge (nothing of
/// its own between it and the app sidebar). Shown sidebar: a plain `work_panel` that fills
/// the room. Hidden: the canvas fills the window edge to edge, with no frame around it, and
/// the page's header row should start at [`super::row_start`] to clear the lights.
pub fn work_area(
    content: AnyElement,
    rush: RushTheme,
    state: &AppState,
    _window: &Window,
) -> AnyElement {
    // Framed while any of the sidebar is on screen, so the frame leaves with the slide's end.
    let panel = if state.sidebar.shown(std::time::Instant::now()) > 0.0 {
        rush.work_panel(div())
    } else {
        div().bg(rush.canvas)
    };
    panel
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
pub fn show_sidebar_notch(window: &Window) -> AnyElement {
    let fullscreen = super::traffic_lights_hidden(window);
    window_drag(h_flex().id("sidebar-notch"))
        .absolute()
        .top_0()
        .left_0()
        .w(notch_width(fullscreen))
        .h(WINDOW_HEADER_HEIGHT)
        .pl(lights_padding(px(12.0), px(0.0), fullscreen))
        .items_center()
        .child(sidebar_toggle("sidebar-show", false))
        .into_any_element()
}

/// The sidebar button: "Hide sidebar" in the sidebar's header, "Show sidebar" in the notch.
/// It sends the same action as ⌘\.
pub fn sidebar_toggle(id: &'static str, visible: bool) -> gpui_component::button::Button {
    let tooltip = if visible {
        "Hide sidebar"
    } else {
        "Show sidebar"
    };
    super::header_icon_button(id, KitIcon::PanelLeft, tooltip).on_click(|_, window, cx| {
        window.dispatch_action(Box::new(ToggleSidebar), cx);
    })
}
