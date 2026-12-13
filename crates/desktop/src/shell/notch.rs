//! While the app sidebar is hidden, a page's `canvas` work panel takes the window's full
//! width and keeps a small `chrome` notch at its top left, under the traffic lights' centre
//! line, holding the "Show sidebar" button. The notch is a hole in the work panel, never
//! `chrome` painted over it, so the window's vibrancy shows through it as it does through
//! the sidebar.

use gpui::{
    AnyElement, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Pixels, Styled as _, Window, canvas, div, point, px,
};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::sidebar_state::notch_width;
use super::{WINDOW_HEADER_HEIGHT, lights_padding, window_drag};
use crate::app_menu::ToggleSidebar;
use crate::state::AppState;
use crate::theme::{RADIUS_WORK, RushTheme};

/// A page's `canvas` work panel for a page that starts at the window's left edge (nothing of
/// its own between it and the app sidebar). Shown sidebar: a plain `work_panel` that fills
/// the room. Hidden: the panel with the notch cut out of its top left (rounded where it
/// meets `chrome`), so the page's header row should start at [`super::row_start`].
pub fn work_area(
    content: AnyElement,
    rush: RushTheme,
    state: &AppState,
    window: &Window,
) -> AnyElement {
    if state.sidebar.visible() {
        return rush
            .work_panel(div())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(content)
            .into_any_element();
    }

    let width = notch_width(window.is_fullscreen());
    let shadow = || {
        div()
            .absolute()
            .inset_0()
            .rounded_tl(RADIUS_WORK)
            .rounded_bl(RADIUS_WORK)
            .shadow(rush.shadow_panel())
    };
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(shadow().top(WINDOW_HEADER_HEIGHT))
        .child(shadow().left(width))
        .child(notched_canvas(width, WINDOW_HEADER_HEIGHT, rush.canvas))
        .child(
            v_flex()
                .relative()
                .size_full()
                .overflow_hidden()
                .child(content),
        )
        .into_any_element()
}

/// The hidden sidebar's notch: drags the window and holds the "Show sidebar" button just
/// past the traffic lights. The shell lays it over the page's top left corner.
pub fn show_sidebar_notch(window: &Window) -> AnyElement {
    let fullscreen = window.is_fullscreen();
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
    super::page_sidebar::header_icon_button(id, KitIcon::PanelLeft, tooltip).on_click(
        |_, window, cx| {
            window.dispatch_action(Box::new(ToggleSidebar), cx);
        },
    )
}

/// The work area's `canvas` with the notch cut out of its top left: rounded where the work
/// area meets `chrome` (the left corners, the corner under the notch and the one beside it)
/// and where the notch meets the work area.
fn notched_canvas(notch_w: Pixels, notch_h: Pixels, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window: &mut Window, _| {
            let r = RADIUS_WORK;
            let radii = point(r, r);
            let o = bounds.origin;
            let (w, h) = (bounds.size.width, bounds.size.height);
            if w < notch_w + r * 2.0 || h < notch_h + r * 2.0 {
                window.paint_quad(gpui::fill(bounds, color));
                return;
            }
            let at = |x: Pixels, y: Pixels| point(o.x + x, o.y + y);
            let zero = px(0.0);
            let mut path = PathBuilder::fill();
            // Clockwise from the top edge beside the notch.
            path.move_to(at(notch_w + r, zero));
            path.line_to(at(w, zero));
            path.line_to(at(w, h));
            path.line_to(at(r, h));
            path.arc_to(radii, zero, false, true, at(zero, h - r));
            path.line_to(at(zero, notch_h + r));
            path.arc_to(radii, zero, false, true, at(r, notch_h));
            path.line_to(at(notch_w - r, notch_h));
            // The notch's own rounded corner turns the other way.
            path.arc_to(radii, zero, false, false, at(notch_w, notch_h - r));
            path.line_to(at(notch_w, r));
            path.arc_to(radii, zero, false, true, at(notch_w + r, zero));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .inset_0()
}
