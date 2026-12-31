//! Stands in for the system's glass, which no capture has: a grey desktop under as thin a veil as
//! the system leaves over it. It has no colour of its own, for the app gives the glass none.
use gpui::Hsla;
use rushdino_desktop::theme::RushTheme;

/// What lies behind the window.
pub fn desktop(rush: &RushTheme) -> Hsla {
    rush.series.grey.alpha(0.525)
}

/// What the glass leaves over it.
pub fn veil(rush: &RushTheme) -> Hsla {
    rush.canvas.alpha(if rush.is_dark { 0.68 } else { 0.72 })
}
