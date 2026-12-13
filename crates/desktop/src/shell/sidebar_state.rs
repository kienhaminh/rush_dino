//! Whether the app sidebar shows: one window-wide state for every page, and the inset page
//! header rows use to start after the notch that replaces the sidebar while it is hidden.

use gpui::{Pixels, px};

use super::lights_padding;
use crate::state::AppState;

/// The app sidebar's width.
pub const APP_SIDEBAR_WIDTH: Pixels = px(256.0);

/// Below this window width the sidebar hides itself (until the operator says otherwise).
pub const AUTO_HIDE_WIDTH: Pixels = px(1000.0);

/// A notch button: the 28px square icon button of the header rows.
pub const NOTCH_BUTTON: Pixels = px(28.0);
/// Room after the notch's button before its rounded corner.
const NOTCH_TRAIL: Pixels = px(12.0);

/// The sidebar's visibility. Kept for the session only, like other panel state.
///
/// The operator's choice (⌘\, the header button, the notch) wins over the window width; the
/// width decides only while the operator has not chosen. A "show" chosen in a narrow window
/// lasts until the window crosses the threshold again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SidebarState {
    /// `Some(true)` hidden by hand, `Some(false)` shown by hand, `None` left to the width.
    by_hand: Option<bool>,
    /// The window is narrower than [`AUTO_HIDE_WIDTH`].
    narrow: bool,
}

impl SidebarState {
    pub fn visible(&self) -> bool {
        match self.by_hand {
            Some(hidden) => !hidden,
            None => !self.narrow,
        }
    }

    /// ⌘\ and the header and notch buttons: flips what is showing now.
    pub fn toggle(&mut self) {
        self.by_hand = Some(self.visible());
    }

    /// The window's width changed. Returns whether the sidebar's visibility changed.
    pub fn set_window_width(&mut self, width: Pixels) -> bool {
        let before = self.visible();
        let narrow = width < AUTO_HIDE_WIDTH;
        if narrow != self.narrow {
            self.narrow = narrow;
            // A "show" by hand in a narrow window belongs to that stay; leaving the narrow
            // range (or entering it) hands the decision back to the width.
            if self.by_hand == Some(false) {
                self.by_hand = None;
            }
        }
        self.visible() != before
    }
}

/// Width of the notch that holds the "Show sidebar" button while the sidebar is hidden:
/// past the traffic lights (none in full screen), the button, a little room.
pub fn notch_width(fullscreen: bool) -> Pixels {
    lights_padding(px(12.0), px(0.0), fullscreen) + NOTCH_BUTTON + NOTCH_TRAIL
}

/// The left inset a page's header row at the window's top-left keeps: nothing while the
/// sidebar shows (the row then starts beside it), the notch's width while it is hidden.
pub fn header_inset_for(sidebar_visible: bool, fullscreen: bool) -> Pixels {
    if sidebar_visible {
        px(0.0)
    } else {
        notch_width(fullscreen)
    }
}

/// How much window width the app sidebar takes now.
pub fn app_sidebar_width(state: &AppState) -> Pixels {
    if state.sidebar.visible() {
        APP_SIDEBAR_WIDTH
    } else {
        px(0.0)
    }
}

/// [`header_inset_for`] for the current state and window: add it to the row's own padding, or
/// use [`row_start`].
pub fn header_inset(state: &AppState, window: &gpui::Window) -> Pixels {
    header_inset_for(state.sidebar.visible(), window.is_fullscreen())
}

/// Left padding for a header row at the window's top-left edge (the first row of whatever is
/// left of the page's work panel, or of the panel itself): the row's own `pad`, or the
/// notch's width when that is more.
pub fn row_start(pad: Pixels, state: &AppState, window: &gpui::Window) -> Pixels {
    pad.max(header_inset(state, window))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: the sidebar starts hidden, or a press does not bring it back.
    #[test]
    fn toggling_hides_then_shows_the_sidebar() {
        let mut sidebar = SidebarState::default();
        assert!(sidebar.visible());
        sidebar.toggle();
        assert!(!sidebar.visible());
        sidebar.toggle();
        assert!(sidebar.visible());
    }

    // Failure cases: a window under 1000px keeps the sidebar, 1000px itself hides it, or
    // widening does not bring an auto-hidden sidebar back.
    #[test]
    fn a_narrow_window_hides_the_sidebar_and_widening_brings_it_back() {
        let mut sidebar = SidebarState::default();
        assert!(
            !sidebar.set_window_width(px(1000.0)),
            "1000px is wide enough"
        );
        assert!(sidebar.visible());
        assert!(sidebar.set_window_width(px(999.0)));
        assert!(!sidebar.visible());
        assert!(
            !sidebar.set_window_width(px(800.0)),
            "still narrow, no change"
        );
        assert!(sidebar.set_window_width(px(1400.0)));
        assert!(sidebar.visible());
    }

    // Failure case: widening the window re-shows a sidebar the operator hid by hand.
    #[test]
    fn a_sidebar_hidden_by_hand_stays_hidden_when_the_window_widens() {
        let mut sidebar = SidebarState::default();
        sidebar.toggle();
        assert!(!sidebar.set_window_width(px(700.0)));
        assert!(!sidebar.set_window_width(px(1600.0)));
        assert!(!sidebar.visible());
        sidebar.toggle();
        assert!(sidebar.visible());
    }

    // Failure cases: showing the sidebar by hand in a narrow window is undone at once, or
    // sticks after the window has been widened and narrowed again.
    #[test]
    fn a_sidebar_shown_by_hand_in_a_narrow_window_lasts_that_stay() {
        let mut sidebar = SidebarState::default();
        sidebar.set_window_width(px(800.0));
        sidebar.toggle();
        assert!(sidebar.visible());
        assert!(!sidebar.set_window_width(px(900.0)), "same stay");
        assert!(sidebar.visible());
        assert!(!sidebar.set_window_width(px(1200.0)), "wide: shown anyway");
        assert!(sidebar.visible());
        assert!(sidebar.set_window_width(px(700.0)), "narrow again: hidden");
        assert!(!sidebar.visible());
    }

    // Failure cases: a header row keeps an inset while the sidebar shows, or runs under the
    // notch's button while it is hidden; full screen keeps the lights' room.
    #[test]
    fn the_header_inset_is_zero_while_shown_and_the_notch_width_while_hidden() {
        assert_eq!(header_inset_for(true, false), px(0.0));
        assert_eq!(header_inset_for(true, true), px(0.0));
        assert_eq!(header_inset_for(false, false), px(92.0 + 28.0 + 12.0));
        assert_eq!(header_inset_for(false, true), px(12.0 + 28.0 + 12.0));
        assert!(
            header_inset_for(false, false) >= crate::shell::TRAFFIC_LIGHTS_CLEARANCE + NOTCH_BUTTON
        );
    }
}
