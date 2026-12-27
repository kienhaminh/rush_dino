pub mod app_sidebar;
pub mod needs_you;
pub mod notch;
pub mod quota;
pub mod root;
pub mod sidebar_state;
pub mod status;
pub mod updates;

use gpui::{
    DispatchPhase, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    Styled as _, px,
};

pub use notch::work_area;
pub use root::RootShell;
pub use sidebar_state::{
    APP_SIDEBAR_WIDTH, SidebarState, app_sidebar_width, header_inset, header_inset_for,
    notch_shows, notch_width, page_width, row_start, sidebar_width_for,
};

/// Height of the header rows at the window's top edge (the app sidebar's header, page titles,
/// transcript pill, details button), which drag the window and share the macOS traffic
/// lights' centre line, as tall as a macOS toolbar. There is no separate window header row.
pub const WINDOW_HEADER_HEIGHT: gpui::Pixels = gpui::px(52.0);

/// Where the macOS traffic lights sit: the close light's top-left corner in the window,
/// centred in the top header band.
pub const TRAFFIC_LIGHTS_ORIGIN: gpui::Point<gpui::Pixels> = gpui::Point {
    x: px(19.0),
    y: px(19.0),
};

/// How far the three traffic lights reach into the window, measured on macOS 26 (the
/// zoom light ends 60pt after the close light starts).
pub const TRAFFIC_LIGHTS_REACH: gpui::Pixels = px(80.0);

/// Where top-left content starts, from the window's left edge, so it clears the lights.
pub const TRAFFIC_LIGHTS_CLEARANCE: gpui::Pixels = px(92.0);

/// The extra left room an element whose left edge sits at `left` in the window needs so
/// its top row clears the traffic lights; none in full screen, where the lights are gone.
pub fn lights_inset(left: gpui::Pixels, fullscreen: bool) -> gpui::Pixels {
    if fullscreen {
        px(0.0)
    } else {
        (TRAFFIC_LIGHTS_CLEARANCE - left).max(px(0.0))
    }
}

/// Left padding for a top-left row whose left edge sits at `left` in the window: `pad`, or
/// more so its content clears the traffic lights (no more in full screen).
pub fn lights_padding(pad: gpui::Pixels, left: gpui::Pixels, fullscreen: bool) -> gpui::Pixels {
    pad.max(lights_inset(left, fullscreen))
}

/// Whether the window wears macOS's chrome: no title bar, the traffic lights over the top-left
/// corner. Always on macOS; elsewhere only for a capture ([`use_macos_chrome`]).
static MACOS_CHROME: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(cfg!(target_os = "macos"));

/// Screenshots show the Mac app, so a capture on another OS asks for the macOS window: no
/// title bar of its own, and room left for the traffic lights it paints
/// ([`TrafficLightsGuide`]). The app itself never calls this.
pub fn use_macos_chrome() {
    MACOS_CHROME.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn macos_chrome() -> bool {
    MACOS_CHROME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the OS traffic lights are absent (on non-macOS, or fullscreen on macOS).
pub fn traffic_lights_hidden(window: &gpui::Window) -> bool {
    !macos_chrome() || window.is_fullscreen()
}

/// Custom window title bar for non-macOS platforms (provides app icon, title, drag, and
/// Minimize/Maximize/Close buttons). Returns `None` on macOS where traffic lights overlay the header.
#[cfg(target_os = "macos")]
pub fn window_titlebar(
    _title: impl Into<gpui::SharedString>,
    _cx: &gpui::App,
) -> Option<gpui::AnyElement> {
    None
}

/// Custom window title bar for non-macOS platforms (provides app icon, title, drag, and
/// Minimize/Maximize/Close buttons); none in a capture that draws the macOS window.
#[cfg(not(target_os = "macos"))]
pub fn window_titlebar(
    title: impl Into<gpui::SharedString>,
    cx: &gpui::App,
) -> Option<gpui::AnyElement> {
    use gpui::{ParentElement as _, Styled as _, div, img};
    use gpui_component::{TitleBar, h_flex};

    if macos_chrome() {
        return None;
    }

    use crate::theme::{ActiveRushTheme as _, ICON_LG, RADIUS_SM, TYPE_SECONDARY, TypeScale as _};

    let rush = *cx.rush_theme();
    Some(
        TitleBar::new()
            .bg(rush.chrome_frame())
            .border_color(rush.hair)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        img(crate::assets::APP_ICON)
                            .size(ICON_LG)
                            .rounded(RADIUS_SM)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text_subtle)
                            .child(title.into()),
                    ),
            )
            .into_any_element(),
    )
}

/// Marks a press on the element as taken, so the `window_drag` row it sits in does not drag
/// (or zoom) the window. Every plain `on_click` element inside a drag row wears it; `Button`
/// already takes its press. Page content outside drag rows needs nothing: only `window_drag`
/// zones drag, and none sits under page content.
pub fn stops_window_drag<E: InteractiveElement>(element: E) -> E {
    element.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// The three traffic lights for offscreen captures, which have no native window controls.
pub struct TrafficLightsGuide(pub [gpui::Hsla; 3]);

impl gpui::Global for TrafficLightsGuide {}

/// A point in screen coordinates (macOS: points, origin at the bottom left).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

/// A window drag from a header area, as macOS title bars behave: a press grabs the window,
/// each move with the button still down puts the window where the pointer carried it, a
/// release or a move after the button rose lets go, and a double click zooms instead.
/// AppKit's own app-started drag (`performWindowDragWithEvent`) does nothing for this
/// window, so the shell moves it itself. Drag areas can stack (a page header over a parent
/// band); the first one a press reaches handles it, the rest leave it.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct WindowDrag {
    grab: Option<Grab>,
    /// A drag area handled the current press; cleared when the button rises.
    pressed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Grab {
    pointer: ScreenPoint,
    origin: ScreenPoint,
}

impl gpui::Global for WindowDrag {}

/// What a header area does with a press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowDragAction {
    None,
    Zoom,
}

impl WindowDrag {
    /// A left press on the area's blank part (`taken` when a control inside took it), with
    /// the pointer and the window origin at that moment.
    pub fn press(
        &mut self,
        click_count: usize,
        taken: bool,
        pointer: ScreenPoint,
        origin: ScreenPoint,
    ) -> WindowDragAction {
        if self.pressed {
            return WindowDragAction::None;
        }
        self.pressed = true;
        self.grab = None;
        if taken {
            return WindowDragAction::None;
        }
        if click_count == 2 {
            return WindowDragAction::Zoom;
        }
        if click_count == 1 {
            self.grab = Some(Grab { pointer, origin });
        }
        WindowDragAction::None
    }

    /// The pointer moved (`left_down` while the left button is held): the window origin
    /// that keeps the grabbed spot under the pointer, if the window is grabbed.
    pub fn moved(&mut self, left_down: bool, pointer: ScreenPoint) -> Option<ScreenPoint> {
        if !left_down {
            self.release();
        }
        let grab = self.grab?;
        Some(ScreenPoint {
            x: grab.origin.x + pointer.x - grab.pointer.x,
            y: grab.origin.y + pointer.y - grab.pointer.y,
        })
    }

    pub fn release(&mut self) {
        self.grab = None;
        self.pressed = false;
    }
}

/// Makes the element's blank area move the window (double-click zooms, as on a title bar).
/// Controls inside it that take the press (buttons, inputs) are left alone. The drag itself
/// follows the pointer through [`window_drag_tracker`].
pub fn window_drag<E: InteractiveElement>(element: E) -> E {
    element.on_mouse_down(MouseButton::Left, |event, window, cx| {
        let taken = window.default_prevented();
        let (pointer, origin) = native_window::grab();
        let action =
            cx.default_global::<WindowDrag>()
                .press(event.click_count, taken, pointer, origin);
        if action == WindowDragAction::Zoom {
            window.titlebar_double_click();
        }
    })
}

/// Carries a grabbed window along with the pointer. It listens window-wide rather than on
/// the header, since a quick drag leaves the header (and its hover) before the window
/// catches up. The shell renders it once.
pub fn window_drag_tracker() -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let left_down = event.pressed_button == Some(MouseButton::Left);
                let pointer = native_window::pointer();
                if let Some(origin) = cx.default_global::<WindowDrag>().moved(left_down, pointer) {
                    native_window::move_to(origin, window);
                    #[cfg(not(target_os = "macos"))]
                    cx.default_global::<WindowDrag>().release();
                }
            });
            window.on_mouse_event(|event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    cx.default_global::<WindowDrag>().release();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// The platform side of a header drag: the pointer and window origin in screen
/// coordinates, and moving the window.
#[cfg(target_os = "macos")]
mod native_window {
    use super::ScreenPoint;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect};
    use std::cell::RefCell;

    thread_local! {
        /// The window a press grabbed, taken from the press event itself.
        static GRABBED: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    }

    pub fn pointer() -> ScreenPoint {
        let at: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
        ScreenPoint { x: at.x, y: at.y }
    }

    /// Remembers the pressed window and returns the pointer and its origin.
    pub fn grab() -> (ScreenPoint, ScreenPoint) {
        let window = unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let event: *mut AnyObject = msg_send![app, currentEvent];
            if event.is_null() {
                None
            } else {
                let window: *mut AnyObject = msg_send![event, window];
                Retained::retain(window)
            }
        };
        let origin = window
            .as_ref()
            .map(|window| {
                let frame: NSRect = unsafe { msg_send![&**window, frame] };
                ScreenPoint {
                    x: frame.origin.x,
                    y: frame.origin.y,
                }
            })
            .unwrap_or_default();
        GRABBED.with(|grabbed| *grabbed.borrow_mut() = window);
        (pointer(), origin)
    }

    /// Moves the grabbed window, kept where AppKit allows a window on its screen (never
    /// under the menu bar).
    pub fn move_to(origin: ScreenPoint, _: &mut gpui::Window) {
        GRABBED.with(|grabbed| {
            let Some(window) = grabbed.borrow().clone() else {
                return;
            };
            unsafe {
                let mut frame: NSRect = msg_send![&*window, frame];
                frame.origin = NSPoint::new(origin.x, origin.y);
                let screen: *mut AnyObject = msg_send![&*window, screen];
                let frame: NSRect =
                    msg_send![&*window, constrainFrameRect: frame, toScreen: screen];
                let _: () = msg_send![&*window, setFrameOrigin: frame.origin];
            }
        });
    }
}

/// Elsewhere the platform runs the move itself once asked during a drag.
#[cfg(not(target_os = "macos"))]
mod native_window {
    use super::ScreenPoint;

    pub fn pointer() -> ScreenPoint {
        ScreenPoint::default()
    }

    pub fn grab() -> (ScreenPoint, ScreenPoint) {
        (ScreenPoint::default(), ScreenPoint::default())
    }

    pub fn move_to(_: ScreenPoint, window: &mut gpui::Window) {
        window.start_window_move();
    }
}

/// An icon button of a header row: bare in the app sidebar's, on a `theme::toolbar_group` in a
/// page's. One that stands alone there is a `theme::glass_button`.
pub fn header_icon_button(
    id: impl Into<gpui::ElementId>,
    icon: gpui_kit_assets::IconName,
    tooltip: impl Into<gpui::SharedString>,
) -> crate::theme::ThemeButton {
    use gpui::ParentElement as _;
    let tooltip = tooltip.into();
    crate::theme::icon_button(id)
        .p_0()
        .tooltip(tooltip.clone())
        .accessibility_label(tooltip)
        .child(gpui_component::Icon::new(icon).size(crate::theme::ICON_LG))
}

/// Shows or hides the details beside a page, as an inspector's button does in a Mac toolbar. It
/// ends the page's header row and keeps that place while the panel slides in under it or away, so
/// the press that hides the details can be taken back on the spot. Lay it over both, last.
pub fn details_toggle(
    app_state: &gpui::Entity<crate::state::AppState>,
    id: &'static str,
    shown: bool,
    act: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    use gpui::{ParentElement as _, Styled as _};
    let label = if shown {
        "Hide details"
    } else {
        "Show details"
    };
    gpui::div()
        .absolute()
        .top(HEADER_EDGE_INSET)
        .right(HEADER_EDGE_INSET)
        .child(
            header_glass_button(
                app_state,
                id,
                gpui_kit_assets::IconName::PanelRight,
                label,
                act,
            )
            .toggled(shown),
        )
}

/// The system's button is pressed above everything the page draws, also above the scrim of
/// "Needs You", which any press beside the sheet closes.
pub(crate) fn header_glass_button(
    app_state: &gpui::Entity<crate::state::AppState>,
    id: &'static str,
    icon: gpui_kit_assets::IconName,
    label: &'static str,
    act: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> crate::theme::GlassButton {
    let app_state = app_state.clone();
    crate::theme::glass_button(id, icon, label, move |window, cx| {
        app_state.update(cx, |state, cx| state.close_needs_you(cx));
        act(window, cx);
    })
}

/// The same room above a header row's trailing control and beside it, so it follows the
/// window's corner (`HEADER_EDGE_INSET * 2.0 + TOOLBAR_HEIGHT == WINDOW_HEADER_HEIGHT`).
pub const HEADER_EDGE_INSET: gpui::Pixels = gpui::px(8.0);

/// Right padding of a header row that [`details_toggle`] ends, with `share` of the panel on
/// screen: the panel carries the button past the row's end, the row itself gives it room.
pub fn row_end(pad: gpui::Pixels, share: f32) -> gpui::Pixels {
    let toggle = crate::theme::TOOLBAR_HEIGHT + HEADER_EDGE_INSET * 2.0;
    pad.max(toggle * (1.0 - share.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> ScreenPoint {
        ScreenPoint { x, y }
    }

    // Failure cases: the window jumps on the press, lags or drifts from the pointer while
    // dragging, moves without a press, keeps moving after the button rose or was released,
    // drags on a double click instead of zooming, or drags when a control took the press.
    #[test]
    fn a_header_press_then_moves_carry_the_window_with_the_pointer() {
        let mut drag = WindowDrag::default();
        let origin = at(300.0, 200.0);
        assert_eq!(
            drag.press(1, false, at(700.0, 900.0), origin),
            WindowDragAction::None
        );
        assert_eq!(drag.moved(true, at(710.0, 895.0)), Some(at(310.0, 195.0)));
        assert_eq!(
            drag.moved(true, at(650.0, 920.0)),
            Some(at(250.0, 220.0)),
            "every move follows the pointer from the press"
        );
        drag.release();
        assert_eq!(drag.moved(true, at(0.0, 0.0)), None, "released");

        assert_eq!(drag.moved(true, at(1.0, 1.0)), None, "no press, no drag");

        drag.press(1, false, at(0.0, 0.0), origin);
        assert_eq!(drag.moved(false, at(5.0, 5.0)), None, "the button rose");
        assert_eq!(
            drag.moved(true, at(9.0, 9.0)),
            None,
            "stays disarmed after it rose"
        );

        assert_eq!(
            drag.press(2, false, at(0.0, 0.0), origin),
            WindowDragAction::Zoom
        );
        drag.release();
        assert_eq!(drag.moved(true, at(5.0, 5.0)), None);

        assert_eq!(
            drag.press(1, true, at(0.0, 0.0), origin),
            WindowDragAction::None
        );
        drag.release();
        assert_eq!(
            drag.moved(true, at(5.0, 5.0)),
            None,
            "a control took the press"
        );
    }

    // Failure case: the traffic lights fall off the page header rows' centre line.
    #[test]
    fn the_traffic_lights_sit_inside_the_window_header_row() {
        let light = px(14.0);
        assert!(TRAFFIC_LIGHTS_ORIGIN.y + light <= WINDOW_HEADER_HEIGHT);
        assert_eq!(
            TRAFFIC_LIGHTS_ORIGIN.y * 2.0 + light,
            WINDOW_HEADER_HEIGHT,
            "centred in the row"
        );
    }

    // Failure cases: a long name in the header row runs under the details button; the row keeps
    // that room while the panel holds the button; the button leaves the row's centre line.
    #[test]
    fn a_header_row_makes_room_for_the_details_button_as_the_panel_leaves() {
        let toggle = HEADER_EDGE_INSET + crate::theme::TOOLBAR_HEIGHT;
        assert!(row_end(px(16.0), 0.0) >= toggle + px(8.0));
        assert_eq!(row_end(px(16.0), 1.0), px(16.0), "the panel holds it");
        assert!(row_end(px(16.0), 0.5) < row_end(px(16.0), 0.0));
        assert_eq!(
            HEADER_EDGE_INSET * 2.0 + crate::theme::TOOLBAR_HEIGHT,
            WINDOW_HEADER_HEIGHT,
            "centred in the row"
        );
    }

    // Failure cases: content at the window edge starts under the lights; content that
    // already clears them gets pushed further; full screen (no lights) keeps an inset.
    #[test]
    fn top_left_content_is_inset_just_enough_to_clear_the_traffic_lights() {
        assert!(TRAFFIC_LIGHTS_CLEARANCE >= TRAFFIC_LIGHTS_REACH + px(8.0));
        assert_eq!(lights_inset(px(0.0), false), px(92.0), "window edge");
        assert_eq!(lights_inset(px(300.0), false), px(0.0), "already clear");
        assert_eq!(lights_inset(px(0.0), true), px(0.0), "full screen");
    }

    // Failure cases: a row at the window edge keeps its own smaller padding under the lights;
    // a centred column that already clears them gets pushed; full screen keeps an inset.
    #[test]
    fn a_rows_left_padding_grows_only_as_far_as_the_lights_need() {
        let edge = px(0.0);
        assert_eq!(
            lights_padding(px(12.0), edge, false),
            px(92.0),
            "sidebar row"
        );
        assert_eq!(
            lights_padding(px(120.0), edge, false),
            px(120.0),
            "already padded past them"
        );
        assert_eq!(
            lights_padding(px(12.0), edge, true),
            px(12.0),
            "full screen"
        );
        // A 960px column centred in a 1240px window starts at 164.
        assert_eq!(
            lights_padding(px(32.0), px(164.0), false),
            px(32.0),
            "stays put"
        );
    }

    // Failure cases: two drag areas under one press both act on it, so a double click
    // zooms twice and cancels out; the press after a release is ignored.
    #[test]
    fn one_press_is_handled_by_one_drag_area() {
        let mut drag = WindowDrag::default();
        let origin = at(300.0, 200.0);
        assert_eq!(
            drag.press(2, false, at(0.0, 0.0), origin),
            WindowDragAction::Zoom
        );
        assert_eq!(
            drag.press(2, false, at(0.0, 0.0), origin),
            WindowDragAction::None,
            "the strip under the header leaves it"
        );
        drag.release();
        drag.press(1, false, at(0.0, 0.0), origin);
        drag.press(1, false, at(0.0, 0.0), origin);
        assert_eq!(
            drag.moved(true, at(5.0, 5.0)),
            Some(at(305.0, 205.0)),
            "still grabbed"
        );
        drag.release();
        drag.press(1, true, at(0.0, 0.0), origin);
        drag.moved(false, at(0.0, 0.0));
        assert_eq!(
            drag.press(2, false, at(0.0, 0.0), origin),
            WindowDragAction::Zoom,
            "a move with the button up ends the press"
        );
    }
}
