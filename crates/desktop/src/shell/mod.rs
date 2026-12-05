pub mod page_sidebar;
pub mod rail;
pub mod root;
pub mod status;

use gpui::{
    DispatchPhase, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    Styled as _, px,
};

pub use root::RootShell;

/// Height of the page header rows at the window's top edge (page titles, sidebar actions,
/// transcript pill, inspector close), which drag the window and share the macOS traffic
/// lights' centre line. There is no separate window header row.
pub const WINDOW_HEADER_HEIGHT: gpui::Pixels = gpui::px(46.0);

/// Where the macOS traffic lights sit: the close light's top-left corner in the window,
/// centred in the top header band; the close light's centre lies on the rail icons'
/// centre line (48px rail: x = 24 - 7).
pub const TRAFFIC_LIGHTS_ORIGIN: gpui::Point<gpui::Pixels> = gpui::Point {
    x: px(17.0),
    y: px(16.0),
};

/// How far the three traffic lights reach into the window, measured on macOS 26 (the
/// zoom light ends at about 77pt).
pub const TRAFFIC_LIGHTS_REACH: gpui::Pixels = px(78.0);

/// Left inset, from a page's left edge beside the rail, that a header row at the window top
/// keeps so its first item clears the traffic lights (mock `.side .lh{padding-left:44px}`).
pub const LIGHTS_INSET: gpui::Pixels = px(44.0);

/// Set by snapshot captures: the shell paints where the traffic lights sit, since snapshot
/// windows have none, so a page header running under them shows in review.
pub struct TrafficLightsGuide;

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
/// window, so the shell moves it itself.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct WindowDrag {
    grab: Option<Grab>,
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
            self.grab = None;
        }
        let grab = self.grab?;
        Some(ScreenPoint {
            x: grab.origin.x + pointer.x - grab.pointer.x,
            y: grab.origin.y + pointer.y - grab.pointer.y,
        })
    }

    pub fn release(&mut self) {
        self.grab = None;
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
        assert_eq!(drag.moved(true, at(5.0, 5.0)), None);

        assert_eq!(
            drag.press(1, true, at(0.0, 0.0), origin),
            WindowDragAction::None
        );
        assert_eq!(
            drag.moved(true, at(5.0, 5.0)),
            None,
            "a control took the press"
        );
    }

    // Failure case: a page header row's first item runs under the traffic lights.
    #[test]
    fn the_lights_inset_clears_the_traffic_lights() {
        assert!(rail::RAIL_WIDTH + LIGHTS_INSET >= TRAFFIC_LIGHTS_REACH + px(12.0));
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
}
