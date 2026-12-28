//! AppKit's glass button, in the page's own window over what gpui draws there.

use std::sync::Arc;

use futures::channel::mpsc::UnboundedSender;
use gpui::{App, AssetSource, Window};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility as _, NSAppearanceCustomization as _, NSAutoresizingMaskOptions, NSBezelStyle,
    NSButton, NSCellImagePosition, NSControlBorderShape, NSControlSize, NSView, NSWindow,
    NSWindowOrderingMode,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::Look;
use crate::glass::native_window;
use crate::theme::ICON_LG;
use crate::theme::menu::picture;

// An offscreen capture can simulate the backdrop, but cannot show an AppKit button.
pub(super) fn has_glass(cx: &App) -> bool {
    cx.has_global::<crate::toolbar_glass::Planes>()
}

define_class!(
    /// It says when it is pressed, and a press on it never drags the window.
    // SAFETY: a button may be subclassed, and this one has no Drop.
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "RushGlassButton"]
    #[ivars = UnboundedSender<()>]
    struct Button;

    impl Button {
        #[unsafe(method(pressed:))]
        fn pressed(&self, _sender: Option<&AnyObject>) {
            let _ = self.ivars().unbounded_send(());
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn moves_the_window(&self) -> bool {
            false
        }
    }
);

impl Button {
    fn new(pressed: UnboundedSender<()>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(pressed);
        // SAFETY: the way every view is made.
        let button: Retained<Self> = unsafe { msg_send![super(this), init] };
        button.setBezelStyle(NSBezelStyle::Glass);
        button.setBorderShape(NSControlBorderShape::Circle);
        // As tall as what stands in a toolbar.
        button.setControlSize(NSControlSize::ExtraLarge);
        button.setTitle(&NSString::new());
        button.setImagePosition(NSCellImagePosition::ImageOnly);
        // The keyboard and a screen reader find the one in the page.
        button.setRefusesFirstResponder(true);
        button.setAccessibilityElement(false);
        // SAFETY: `pressed:` is the button's own and takes any sender.
        unsafe {
            button.setTarget(Some(&button));
            button.setAction(Some(sel!(pressed:)));
        }
        button
    }
}

pub(super) struct Native {
    page: Retained<NSWindow>,
    button: Retained<Button>,
    icons: Arc<dyn AssetSource>,
}

impl Native {
    pub(super) fn new(page: &Window, pressed: UnboundedSender<()>, cx: &App) -> Option<Self> {
        let page = native_window(page)?;
        let button = Button::new(pressed, MainThreadMarker::new()?);
        let icons = cx.asset_source().clone();
        Some(Self {
            page,
            button,
            icons,
        })
    }

    pub(super) fn lie(&self, look: &Look) {
        let Some(content) = self.page.contentView() else {
            return;
        };
        let button = &*self.button;
        // The app's own icon, in the color the system gives what lies on its glass.
        let icon = self.icons.load(&look.icon.path()).ok().flatten();
        let icon = icon.and_then(|bytes| picture(&bytes, ICON_LG, true));
        button.setImage(icon.as_deref());
        button.setToolTip(Some(&NSString::from_str(&look.label)));
        button.setAppearance(crate::web_page::appearance(look.dark).as_deref());
        // It keeps its corner of a page that takes another size.
        let side = if look.place.center().x > look.room.width / 2.0 {
            NSAutoresizingMaskOptions::ViewMinXMargin
        } else {
            NSAutoresizingMaskOptions::ViewMaxXMargin
        };
        button.setAutoresizingMask(side | NSAutoresizingMaskOptions::ViewMinYMargin);
        let place = NSRect::new(
            NSPoint::new(
                f64::from(look.place.left()),
                content.bounds().size.height - f64::from(look.place.bottom()),
            ),
            NSSize::new(
                f64::from(look.place.size.width),
                f64::from(look.place.size.height),
            ),
        );
        button.setFrame(button.frameForAlignmentRect(place));
        // SAFETY: a view may be asked for the one it lies in.
        if unsafe { button.superview() }.is_none() {
            let view: &NSView = button;
            content.addSubview_positioned_relativeTo(view, NSWindowOrderingMode::Above, None);
        }
        button.setHidden(false);
    }

    pub(super) fn hide(&self) {
        self.button.setHidden(true);
    }

    pub(super) fn leave(&self) {
        self.button.removeFromSuperview();
    }
}
