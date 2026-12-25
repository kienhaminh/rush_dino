//! The clear window over a page. It has the page's size and place, so whatever is drawn in both
//! stands at the same spot, and it lets every click, scroll and drop through to the page.

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Pixels, Size, Styled as _, Window,
};
use gpui_component::Root;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::glass::{Glass, native_window};
pub(super) use crate::theme::clear_window::has_glass;
use crate::theme::clear_window::{draw_anew, join, on_screen, options, part};

pub(super) fn open(
    page: &Window,
    cx: &mut App,
    build: impl FnOnce(Native, &mut App) -> AnyView,
) -> Option<AnyWindowHandle> {
    let (room, page) = (page.viewport_size(), native_window(page)?);
    let glass = Glass::offered()?;
    let mut shown = None;
    let opened = cx.open_window(options(room), |window, cx| {
        let window_handle = window.window_handle();
        let native = native_window(window).map(|native| Native {
            page,
            window: window_handle,
            native,
            glass,
        });
        shown = native.clone();
        let pane = match native {
            Some(native) => build(native, cx),
            None => cx.new(|_| gpui::Empty).into(),
        };
        cx.new(|cx| {
            Root::new(pane, window, cx)
                .bg(gpui::transparent_black())
                .font_weight(crate::fonts::UI_BODY_WEIGHT)
                .font_features(crate::fonts::ui_font_features())
        })
    });
    if let Err(err) = &opened {
        log::error!("Could not lay the chat box on glass: {err:#}");
    }
    shown?.stand(room, cx);
    opened.ok().map(Into::into)
}

#[derive(Clone)]
pub(super) struct Native {
    page: Retained<NSWindow>,
    window: AnyWindowHandle,
    native: Retained<NSWindow>,
    glass: Glass,
}

impl Native {
    fn stand(&self, room: Size<Pixels>, cx: &App) {
        let this = self.clone();
        cx.spawn(async move |_| {
            // Its glass waits for the box.
            this.glass.lie_at(&this.native, NSRect::ZERO, 0.0, false);
            this.glass.hide();
            this.native.setIgnoresMouseEvents(true);
            this.native.setExcludedFromWindowsMenu(true);
            // SAFETY: both take a BOOL and answer nothing. What the window shows is in the page
            // already, for whoever has the screen read to them.
            unsafe {
                let _: () = msg_send![&*this.native, setAccessibilityElement: false];
                let _: () = msg_send![&*this.native, setAccessibilityHidden: true];
            }
            this.over_page(room);
            join(&this.page, &this.native);
            this.native
                .setCollectionBehavior(NSWindowCollectionBehavior::IgnoresCycle);
        })
        .detach();
    }

    fn over_page(&self, room: Size<Pixels>) {
        let whole = Bounds::new(gpui::Point::default(), room);
        if let Some(place) = on_screen(&self.page, whole) {
            self.native.setFrame_display(place, true);
        }
    }

    /// The page has another size.
    pub(super) fn cover(&self, room: Size<Pixels>, cx: &App) {
        let this = self.clone();
        cx.spawn(async move |cx| {
            this.over_page(room);
            let _ = cx.update(|cx| this.window.update(cx, |_, window, _| draw_anew(window)));
        })
        .detach();
    }

    pub(super) fn cut(
        &self,
        place: Bounds<Pixels>,
        corners: Pixels,
        room: Size<Pixels>,
        dark: bool,
        cx: &App,
    ) {
        let this = self.clone();
        let place = NSRect::new(
            NSPoint::new(
                f64::from(place.left()),
                f64::from(room.height - place.bottom()),
            ),
            NSSize::new(f64::from(place.size.width), f64::from(place.size.height)),
        );
        cx.spawn(async move |_| {
            this.glass
                .lie_at(&this.native, place, f64::from(corners), dark);
        })
        .detach();
    }

    pub(super) fn lift(&self, cx: &App) {
        let this = self.clone();
        cx.spawn(async move |_| this.glass.hide()).detach();
    }

    pub(super) fn leave(&self) {
        part(&self.native);
    }
}
