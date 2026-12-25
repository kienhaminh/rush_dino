//! The system's Liquid Glass, on macOS 26 and later: a sheet of it that a window's content lies on.
//! The app never draws glass of its own, so without the system's its windows are opaque.
//! What is drawn on a sheet takes its colours from [`crate::theme::RushTheme::on_glass`].

#[cfg(target_os = "macos")]
pub use mac::{Glass, native_window};

#[cfg(not(target_os = "macos"))]
pub use elsewhere::Glass;

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::rc::Rc;

    use objc2::MainThreadOnly as _;
    use objc2::rc::Retained;
    use objc2::runtime::AnyClass;
    use objc2_app_kit::{
        NSAppearanceCustomization as _, NSAutoresizingMaskOptions, NSGlassEffectView,
        NSGlassEffectViewStyle, NSView, NSWindow, NSWindowOrderingMode, NSWindowStyleMask,
    };
    use objc2_foundation::NSRect;
    use objc2_quartz_core::kCACornerCurveContinuous;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The AppKit window under a window gpui made.
    pub fn native_window(window: &impl HasWindowHandle) -> Option<Retained<NSWindow>> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: gpui hands out the view of a window that is open.
        let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
        view.window()
    }

    /// One window's sheet, once it has been laid. The window has to be transparent.
    #[derive(Clone)]
    pub struct Glass(Rc<RefCell<Option<Retained<NSGlassEffectView>>>>);

    impl Glass {
        /// macOS has it since version 26.
        pub fn offered() -> Option<Self> {
            AnyClass::get(c"NSGlassEffectView").map(|_| Self(Rc::default()))
        }

        /// Lies under everything in the window, light or dark as the app is: the system may be the
        /// other. The window keeps its own frame, which cuts the sheet's corners.
        pub fn lie_under(&self, window: &NSWindow, dark: bool) {
            self.0.borrow_mut().get_or_insert_with(|| lay(window, 0.0));
            self.follow(dark);
        }

        /// Lies under everything in the window and gives it its shape: a frame of the system's
        /// would draw other corners around it, so the window loses it.
        pub fn shape(&self, window: &NSWindow, corners: f64, dark: bool) {
            self.0.borrow_mut().get_or_insert_with(|| {
                unframe(window);
                let sheet = lay(window, corners);
                clip(window, corners);
                sheet
            });
            self.follow(dark);
        }

        /// Lies under a part of what the window shows and has its shape: `place` counts up from the
        /// window's bottom left corner. The window has no frame, and this glass its own shadow.
        pub fn lie_at(&self, window: &NSWindow, place: NSRect, corners: f64, dark: bool) {
            {
                let mut laid = self.0.borrow_mut();
                let sheet = laid.get_or_insert_with(|| {
                    unframe(window);
                    window.setHasShadow(false);
                    let sheet = lay(window, corners);
                    sheet.setAutoresizingMask(NSAutoresizingMaskOptions::ViewNotSizable);
                    sheet
                });
                sheet.setFrame(place);
                sheet.setCornerRadius(corners);
                sheet.setHidden(false);
            }
            self.follow(dark);
        }

        /// Out of sight, until it lies somewhere again.
        pub fn hide(&self) {
            if let Some(sheet) = &*self.0.borrow() {
                sheet.setHidden(true);
            }
        }

        /// The app went light or dark.
        pub fn follow(&self, dark: bool) {
            if let Some(sheet) = &*self.0.borrow() {
                sheet.setAppearance(crate::web_page::appearance(dark).as_deref());
            }
        }

        /// Takes the sheet away, for a window that turns opaque.
        pub fn lift(&self) {
            if let Some(sheet) = self.0.borrow_mut().take() {
                sheet.removeFromSuperview();
            }
        }
    }

    fn unframe(window: &NSWindow) {
        let keys = window.firstResponder();
        window.setStyleMask(window.styleMask() & !NSWindowStyleMask::Titled);
        // Without the frame go the shadow, who takes the keys, and the clicks where little is
        // painted.
        window.setHasShadow(true);
        window.makeFirstResponder(keys.as_deref());
        window.setIgnoresMouseEvents(false);
    }

    /// The sheet casts a shadow of its own, which a window without a frame would cut off square
    /// around the corners. The window casts one already, shaped like what is left.
    fn clip(window: &NSWindow, corners: f64) {
        let Some(content) = window.contentView() else {
            return;
        };
        content.setWantsLayer(true);
        if let Some(layer) = content.layer() {
            layer.setCornerRadius(corners);
            // SAFETY: a constant of Core Animation.
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(true);
        }
    }

    fn lay(window: &NSWindow, corners: f64) -> Retained<NSGlassEffectView> {
        let sheet = NSGlassEffectView::new(window.mtm());
        sheet.setStyle(NSGlassEffectViewStyle::Regular);
        sheet.setCornerRadius(corners);
        sheet.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        if let Some(content) = window.contentView() {
            sheet.setFrame(content.bounds());
            content.addSubview_positioned_relativeTo(&sheet, NSWindowOrderingMode::Below, None);
        }
        sheet
    }
}

#[cfg(not(target_os = "macos"))]
mod elsewhere {
    use std::convert::Infallible;

    #[derive(Clone)]
    pub struct Glass(Infallible);

    impl Glass {
        pub fn offered() -> Option<Self> {
            None
        }

        pub fn follow(&self, _: bool) {
            match self.0 {}
        }

        pub fn lift(&self) {
            match self.0 {}
        }
    }
}
