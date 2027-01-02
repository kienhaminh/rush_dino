//! Whether the app sidebar shows: one window-wide state for every page, and the inset page
//! header rows use to start after the notch that replaces the sidebar while it is hidden.
//! Showing or hiding it by hand slides its width over `theme::SIDEBAR_SLIDE`; the page beside
//! it and the page's header row follow the edge on every frame. An open file covers it: the
//! file's page has the whole window, and the sidebar comes back as it was left.

use std::time::Instant;

use gpui::{Pixels, px};

use super::lights_padding;
use crate::state::AppState;
use crate::theme::SIDEBAR_SLIDE;

/// The app sidebar's width.
pub const APP_SIDEBAR_WIDTH: Pixels = px(296.0);
/// Side inset of what sits along the sidebar's bottom: the footer's rings and buttons, and the
/// status card floating above them.
pub const SIDEBAR_INSET: Pixels = px(10.0);

/// Below this window width the sidebar hides itself (until the operator says otherwise).
pub const AUTO_HIDE_WIDTH: Pixels = px(1000.0);

/// The notch's button.
pub const NOTCH_BUTTON: Pixels = crate::theme::TOOLBAR_HEIGHT;
/// Room after the notch's button before the page's own header row starts.
const NOTCH_TRAIL: Pixels = px(12.0);

/// The sidebar's visibility. Kept for the session only, like other panel state.
///
/// The operator's choice (⌘\, the header button, the notch) wins over the window width; the
/// width decides only while the operator has not chosen. A "show" chosen in a narrow window
/// lasts until the window crosses the threshold again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SidebarState {
    /// `Some(true)` hidden by hand, `Some(false)` shown by hand, `None` left to the width.
    by_hand: Option<bool>,
    /// The window is narrower than [`AUTO_HIDE_WIDTH`].
    narrow: bool,
    /// A file's page has the whole window: no sidebar, and no button to show it.
    covered: bool,
    /// The slide a toggle or a cover started, if it is still the latest change.
    slide: Option<Slide>,
}

/// A slide from one shown share to the other end, started at `started`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slide {
    started: Instant,
    from: f32,
}

impl SidebarState {
    pub fn visible(&self) -> bool {
        !self.covered
            && match self.by_hand {
                Some(hidden) => !hidden,
                None => !self.narrow,
            }
    }

    /// Whether a file's page has the window to itself.
    pub fn covered(&self) -> bool {
        self.covered
    }

    /// A file's page took the whole window, or gave it back. The operator's choice stays under
    /// it. Slides like [`Self::toggle`]. Returns whether anything changed.
    pub fn cover(&mut self, covered: bool, slide_from: Option<Instant>) -> bool {
        if covered == self.covered {
            return false;
        }
        let from = slide_from.map(|now| self.shown(now));
        self.covered = covered;
        self.slide_to_target(slide_from, from);
        true
    }

    /// ⌘\ and the header and notch buttons: flips what is showing now. With `slide_from`, the
    /// sidebar slides from where it stands at that instant; without, it jumps (Reduce Motion,
    /// screenshots). Nothing to flip while a file covers it.
    pub fn toggle(&mut self, slide_from: Option<Instant>) {
        if self.covered {
            return;
        }
        let from = slide_from.map(|now| self.shown(now));
        self.by_hand = Some(self.visible());
        self.slide_to_target(slide_from, from);
    }

    fn slide_to_target(&mut self, started: Option<Instant>, from: Option<f32>) {
        self.slide = started
            .zip(from)
            .map(|(started, from)| Slide { started, from });
    }

    /// How much of the sidebar's width is on screen at `now`: 0 hidden, 1 shown, eased in
    /// between while a slide runs.
    pub fn shown(&self, now: Instant) -> f32 {
        let target = if self.visible() { 1.0 } else { 0.0 };
        let Some(slide) = self.slide else {
            return target;
        };
        let t = now.saturating_duration_since(slide.started).as_secs_f32()
            / SIDEBAR_SLIDE.as_secs_f32();
        if t >= 1.0 {
            return target;
        }
        let eased = crate::theme::sidebar_slide_eased(t);
        slide.from + (target - slide.from) * eased
    }

    /// A slide is still running at `now` (the shell asks for another frame).
    pub fn sliding(&self, now: Instant) -> bool {
        self.slide
            .is_some_and(|slide| now.saturating_duration_since(slide.started) < SIDEBAR_SLIDE)
    }

    /// The window's width changed. Returns whether the sidebar's visibility changed.
    pub fn set_window_width(&mut self, width: Pixels) -> bool {
        let before = self.visible();
        let narrow = width < AUTO_HIDE_WIDTH;
        // A live resize follows the window: no slide.
        self.slide = None;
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

/// The width of the sidebar when `shown` (0 to 1) of it is on screen.
pub fn sidebar_width_for(shown: f32) -> Pixels {
    APP_SIDEBAR_WIDTH * shown.clamp(0.0, 1.0)
}

/// The left inset a page's header row at the window's top-left keeps when `shown` of the
/// sidebar is on screen: nothing while it shows (the row then starts beside it), the width of
/// the window's `corner` while it is hidden, and in between whatever of the corner the sliding
/// sidebar does not cover, so the row's content never jumps.
pub fn header_inset_for(shown: f32, corner: Pixels) -> Pixels {
    (corner - sidebar_width_for(shown)).max(px(0.0))
}

/// What stands in the window's top-left corner without the sidebar: the notch, or on a file's
/// page the traffic lights alone (nothing in full screen).
fn corner_width(sidebar: &SidebarState, fullscreen: bool) -> Pixels {
    if sidebar.covered() {
        lights_padding(px(0.0), px(0.0), fullscreen)
    } else {
        notch_width(fullscreen)
    }
}

/// The notch's "Show sidebar" button stands over the page while the sidebar leaves the
/// notch's room uncovered; past that the sidebar's own button sits in the same place.
pub fn notch_shows(shown: f32, fullscreen: bool) -> bool {
    sidebar_width_for(shown) < notch_width(fullscreen)
}

/// How much window width the app sidebar takes now.
pub fn app_sidebar_width(state: &AppState) -> Pixels {
    sidebar_width_for(state.sidebar.shown(Instant::now()))
}

/// The width left for the page beside the app sidebar, following the edge while it slides.
pub fn page_width(state: &AppState, window: &gpui::Window) -> Pixels {
    window.viewport_size().width - app_sidebar_width(state)
}

/// [`header_inset_for`] for the current state and window: add it to the row's own padding, or
/// use [`row_start`].
pub fn header_inset(state: &AppState, window: &gpui::Window) -> Pixels {
    header_inset_for(
        state.sidebar.shown(Instant::now()),
        corner_width(&state.sidebar, super::traffic_lights_hidden(window)),
    )
}

/// Left padding for a header row at the window's top-left edge (the first row of whatever is
/// left of the page's work panel, or of the panel itself): the row's own `pad`, or the room
/// the window's corner needs when that is more.
pub fn row_start(pad: Pixels, state: &AppState, window: &gpui::Window) -> Pixels {
    pad.max(header_inset(state, window))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    // Failure cases: narrow/wide auto-hide thresholds fail, manual hide/show does not stick as
    // designed, or a file covering the sidebar loses the prior visibility state.
    #[test]
    fn sidebar_visibility_respects_width_manual_toggle_and_file_cover() {
        // Auto-hide below 1000px and restore when widened.
        let mut sidebar = SidebarState::default();
        for (width, expected_changed, expected_visible) in [
            (1000.0, false, true),
            (999.0, true, false),
            (800.0, false, false),
            (1400.0, true, true),
        ] {
            assert_eq!(sidebar.set_window_width(px(width)), expected_changed);
            assert_eq!(sidebar.visible(), expected_visible);
        }

        // Hidden by hand stays hidden across width changes until toggled back.
        let mut sidebar = SidebarState::default();
        sidebar.toggle(None);
        assert!(!sidebar.set_window_width(px(700.0)));
        assert!(!sidebar.set_window_width(px(1600.0)));
        assert!(!sidebar.visible());
        sidebar.toggle(None);
        assert!(sidebar.visible());

        // Shown by hand in a narrow window lasts that stay and resets after widening/re-narrowing.
        let mut sidebar = SidebarState::default();
        sidebar.set_window_width(px(800.0));
        sidebar.toggle(None);
        assert!(sidebar.visible());
        assert!(!sidebar.set_window_width(px(900.0)), "same stay");
        assert!(sidebar.visible());
        assert!(!sidebar.set_window_width(px(1200.0)), "wide: shown anyway");
        assert!(sidebar.visible());
        assert!(sidebar.set_window_width(px(700.0)), "narrow again: hidden");
        assert!(!sidebar.visible());

        // File cover hides the sidebar and restores prior manual/auto state when uncovered.
        for hidden_by_hand in [false, true] {
            let mut sidebar = SidebarState::default();
            if hidden_by_hand {
                sidebar.toggle(None);
            }
            assert!(sidebar.cover(true, None));
            assert!(!sidebar.visible());
            assert_eq!(corner_width(&sidebar, false), px(92.0), "the lights alone");
            assert_eq!(corner_width(&sidebar, true), px(0.0), "full screen");
            assert!(!sidebar.cover(true, None), "from one file to the next");
            sidebar.toggle(None);
            assert!(!sidebar.set_window_width(px(700.0)));
            assert!(!sidebar.set_window_width(px(1400.0)));
            assert!(sidebar.cover(false, None));
            assert_eq!(sidebar.visible(), !hidden_by_hand);
        }
    }

    // Failure cases: toggles or file covers jump instead of sliding, reverse with a jump, or slide
    // when Reduce Motion / window resize requires an immediate jump.
    #[test]
    fn sidebar_slide_tracks_toggles_covers_reversals_and_instant_jumps() {
        let start = Instant::now();
        let half = start + SIDEBAR_SLIDE / 2;
        let end = start + SIDEBAR_SLIDE;

        // Toggle slides out and completes at SIDEBAR_SLIDE.
        let mut sidebar = SidebarState::default();
        assert_eq!(sidebar.shown(start), 1.0);
        sidebar.toggle(Some(start));
        assert!(!sidebar.visible(), "the state flips at once");
        assert_eq!(sidebar.shown(start), 1.0, "the slide starts where it stood");
        let mid = sidebar.shown(half);
        assert!(mid > 0.0 && mid < 1.0, "half way it is part shown: {mid}");
        assert!(sidebar.sliding(end - Duration::from_millis(1)));
        assert!(!sidebar.sliding(end));
        assert_eq!(sidebar.shown(end), 0.0);
        assert!(SIDEBAR_SLIDE <= Duration::from_millis(300));

        // Reversing mid-slide turns back from the current shown fraction without jumping.
        let mut sidebar = SidebarState::default();
        sidebar.toggle(Some(start));
        sidebar.toggle(Some(half));
        assert!(sidebar.visible());
        assert_eq!(sidebar.shown(half), mid);
        assert!(sidebar.shown(half + SIDEBAR_SLIDE / 4) > mid);
        assert_eq!(sidebar.shown(half + SIDEBAR_SLIDE), 1.0);

        // File cover slides away when visible, and stays at 0 when already hidden.
        let mut sidebar = SidebarState::default();
        sidebar.cover(true, Some(start));
        assert_eq!(sidebar.shown(start), 1.0);
        let cover_mid = sidebar.shown(half);
        assert!(cover_mid > 0.0 && cover_mid < 1.0, "{cover_mid}");
        assert_eq!(sidebar.shown(end), 0.0);

        let mut sidebar = SidebarState::default();
        sidebar.toggle(None);
        sidebar.cover(true, Some(start));
        assert_eq!(sidebar.shown(half), 0.0);

        // Reduce Motion (None) or live window resize jumps without sliding.
        let mut sidebar = SidebarState::default();
        sidebar.toggle(None);
        assert_eq!(sidebar.shown(start), 0.0);
        assert!(!sidebar.sliding(start));

        let mut sidebar = SidebarState::default();
        sidebar.toggle(Some(start));
        sidebar.set_window_width(px(1400.0));
        assert!(!sidebar.sliding(start));
        assert_eq!(sidebar.shown(start), 0.0);
    }

    // Failure cases: a header row keeps an inset while shown, runs under the notch while hidden,
    // or jumps while the sidebar slides past the notch edge.
    #[test]
    fn header_inset_and_notch_track_sidebar_width_across_slide() {
        let (windowed, full) = (notch_width(false), notch_width(true));
        assert_eq!(header_inset_for(1.0, windowed), px(0.0));
        assert_eq!(header_inset_for(1.0, full), px(0.0));
        assert_eq!(header_inset_for(0.0, windowed), px(92.0 + 28.0 + 12.0));
        assert_eq!(header_inset_for(0.0, full), px(12.0 + 28.0 + 12.0));
        assert!(windowed >= crate::shell::TRAFFIC_LIGHTS_CLEARANCE + NOTCH_BUTTON);

        for fullscreen in [false, true] {
            let notch = notch_width(fullscreen);
            for step in 0..=20 {
                let shown = step as f32 / 20.0;
                let start = sidebar_width_for(shown) + header_inset_for(shown, notch);
                assert_eq!(start, sidebar_width_for(shown).max(notch));
                assert_eq!(
                    notch_shows(shown, fullscreen),
                    sidebar_width_for(shown) < notch
                );
            }
        }
    }
}
