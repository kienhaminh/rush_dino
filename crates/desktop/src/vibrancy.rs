//! Whether what floats over a page (a popover) may stand on the system's Liquid Glass: on macOS 26
//! and later, unless the window is in full screen or the system reduces transparency. The window
//! itself is opaque everywhere, its sidebar and header rows included, so what is read and worked
//! in never changes with the desktop behind it.

use gpui::{App, Global, Window};

use crate::glass::Glass;

/// Kept for the app's own windows. Only those opt in ([`enable`]); snapshot windows do not.
#[derive(Default)]
struct FloatsOnGlass(bool);

impl Global for FloatsOnGlass {}

/// The rule, from what the system has and asks for. A full screen window has no desktop behind
/// it, so glass there would only be grey.
fn allowed(has_glass: bool, reduces_transparency: bool, fullscreen: bool) -> bool {
    has_glass && !reduces_transparency && !fullscreen
}

/// Whether a popover stands on glass now.
pub fn floats_on_glass(cx: &App) -> bool {
    cx.try_global::<FloatsOnGlass>().is_some_and(|on| on.0)
}

/// Opts the app window in and applies the current system settings.
pub fn enable(window: &mut Window, cx: &mut App) {
    cx.set_global(FloatsOnGlass::default());
    refresh(window, cx);
}

/// Re-reads Reduce transparency (on window activation) and full screen, and follows Reduce Motion
/// and the accent picked for the whole Mac. A window that never opted in (screenshot windows, which
/// set their own motion) is left alone.
pub fn refresh(window: &mut Window, cx: &mut App) {
    if !cx.has_global::<FloatsOnGlass>() {
        return;
    }
    crate::theme::sync_reduce_motion(cx);
    cx.set_global(FloatsOnGlass(allowed(
        Glass::offered().is_some(),
        system_reduces_transparency(),
        window.is_fullscreen(),
    )));
    if crate::theme::accent::follow_system(cx) {
        let preference = crate::theme::RushTheme::global(cx).preference;
        crate::theme::apply_appearance(preference, Some(window), cx);
        window.refresh();
    }
}

#[cfg(target_os = "macos")]
fn system_reduces_transparency() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

#[cfg(not(target_os = "macos"))]
fn system_reduces_transparency() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: glass asked of a system that has none, while Reduce transparency is on, or in
    // full screen, where it is grey.
    #[test]
    fn popovers_stand_on_glass_only_where_the_system_has_and_allows_it() {
        assert!(allowed(true, false, false));
        for (has_glass, reduces, fullscreen) in [
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            assert!(!allowed(has_glass, reduces, fullscreen));
        }
    }
}
