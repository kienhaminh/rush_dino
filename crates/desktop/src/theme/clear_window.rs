//! What the app's clear windows have in common: a popover, and the chat box on its glass. Each
//! belongs to a page, lies in front of it, and never takes its place. AppKit may call gpui back in
//! the middle of showing, moving or hiding a window, so those calls are made in a spawned task,
//! between two updates.

use std::sync::Once;

use gpui::{
    App, Bounds, Pixels, Size, Window, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions,
};
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{msg_send, sel};
use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior, NSWindowOrderingMode};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::glass::Glass;
use crate::vibrancy::{self, Backdrop};

/// As the main window has it: not on an older macOS, in full screen, or while the system reduces
/// transparency.
pub(super) fn has_glass(cx: &App) -> bool {
    vibrancy::current(cx) == Backdrop::Glass && Glass::offered().is_some()
}

/// A popover takes the keys while its page stays the app's main window, as with AppKit's own, and
/// a window that lets every click through takes neither. gpui lets its panels be both. The page
/// behind a main one turns inactive: its window buttons go grey, and gpui no longer finds it as
/// the active window. And a page that comes back to the screen can lose the keys to the clear
/// window in front of it.
fn know_their_place() {
    extern "C-unwind" fn main(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }
    extern "C-unwind" fn key(panel: &AnyObject, _: Sel) -> Bool {
        // SAFETY: a panel is a window, which answers this with a BOOL.
        let through: bool = unsafe { msg_send![panel, ignoresMouseEvents] };
        Bool::new(!through)
    }
    type Answer = extern "C-unwind" fn(&AnyObject, Sel) -> Bool;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let answers = [
            (sel!(canBecomeMainWindow), main as Answer),
            (sel!(canBecomeKeyWindow), key as Answer),
        ];
        for (asked, answer) in answers {
            let method = AnyClass::get(c"GPUIPanel").and_then(|panel| panel.instance_method(asked));
            let Some(method) = method else {
                log::warn!("gpui's panels have changed: one can take over from its page");
                continue;
            };
            // SAFETY: both methods take nothing and answer a BOOL, as these do.
            unsafe { method.set_implementation(std::mem::transmute::<Answer, Imp>(answer)) };
        }
    });
}

/// Not shown yet, and of a size to start with.
pub(super) fn options(size: Size<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            gpui::Point::default(),
            size,
        ))),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..WindowOptions::default()
    }
}

/// Shows the window in front of its own page only, on the page's desktop, and moving with it.
pub(super) fn join(page: &NSWindow, native: &NSWindow) {
    native.setHidesOnDeactivate(false);
    native.setLevel(page.level());
    native.setCollectionBehavior(NSWindowCollectionBehavior::empty());
    know_their_place();
    // SAFETY: neither window is the other's parent yet.
    unsafe { page.addChildWindow_ordered(native, NSWindowOrderingMode::Above) };
}

/// After the window took another size. Its next frame may still be drawn on a surface of the old
/// one, which the system stretches, and that is what stays if nothing changes afterwards.
pub(super) fn draw_anew(window: &mut Window) {
    window.refresh();
    window.on_next_frame(|window, _| {
        window.refresh();
        window.on_next_frame(|window, _| window.refresh());
    });
}

/// Takes it off the screen, for good.
pub(super) fn part(native: &NSWindow) {
    if let Some(page) = native.parentWindow() {
        page.removeChildWindow(native);
    }
    native.orderOut(None);
}

/// A place in the window's content, on the screens as AppKit counts them: up from the bottom left
/// corner of the main one.
pub(super) fn on_screen(window: &NSWindow, place: Bounds<Pixels>) -> Option<NSRect> {
    let view = window.contentView()?;
    let height = view.bounds().size.height;
    let place = NSRect::new(
        NSPoint::new(f64::from(place.left()), height - f64::from(place.bottom())),
        NSSize::new(f64::from(place.size.width), f64::from(place.size.height)),
    );
    Some(window.convertRectToScreen(view.convertRect_toView(place, None)))
}
