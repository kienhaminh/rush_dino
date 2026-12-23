//! Quick Look's own view of a file, as an element of the file page.

use std::{cell::Cell, path::Path, ptr::NonNull};

use gpui::Window;
use gpui::{
    AnyElement, Context, IntoElement as _, NativeView, ParentElement as _, Styled as _, div,
};
use objc2::{MainThreadMarker, rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::NSAppearanceCustomization as _;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSURL};
use objc2_quick_look_ui::{QLPreviewView, QLPreviewViewStyle};

use super::super::super::{FilePage, keep_app_keys};
use crate::theme::RushTheme;
use crate::web_page::appearance;

pub(super) struct Preview {
    /// The view as an element of the window. It lets go of the view before Quick Look ends.
    element: NativeView,
    look: Look,
}

struct Look {
    view: Retained<QLPreviewView>,
    dark: Cell<Option<bool>>,
}

impl Preview {
    pub(super) fn new(
        file: &Path,
        window: &mut Window,
        cx: &mut Context<FilePage>,
    ) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("the app is busy")?;
        let url = NSURL::from_file_path(file).ok_or("its name can't be read")?;
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(960., 640.));
        let style = QLPreviewViewStyle::Normal;
        // SAFETY: a new view, on the main thread.
        let view = unsafe { QLPreviewView::initWithFrame_style(mtm.alloc(), frame, style) }
            .ok_or("Quick Look did not start")?;
        let look = Look {
            view,
            dark: Cell::new(None),
        };
        // SAFETY: a file of this computer, which Quick Look reads in a process of its own.
        unsafe {
            // The window goes on to other files, so the page is what closes it.
            look.view.setShouldCloseWithWindow(false);
            look.view
                .setPreviewItem(Some(ProtocolObject::from_ref(&*url)));
        }
        // SAFETY: a live NSView that has never been in another view.
        let element = unsafe { NativeView::new(NonNull::from(&*look.view).cast(), window, cx) }
            .map_err(|error| error.to_string())?;
        keep_app_keys(&element);
        Ok(Self { element, look })
    }

    /// Draws the file as it is now, where the user was in it.
    pub(super) fn refresh(&self) {
        let view = &self.look.view;
        // SAFETY: the state is the view's own.
        unsafe {
            let place = view.displayState();
            view.refreshPreviewItem();
            if let Some(place) = place {
                view.setDisplayState(Some(&place));
            }
        }
    }

    pub(super) fn element(&self, rush: &RushTheme, cx: &mut Context<FilePage>) -> AnyElement {
        if self.look.dark.replace(Some(rush.is_dark)) != Some(rush.is_dark) {
            self.look
                .view
                .setAppearance(appearance(rush.is_dark).as_deref());
        }
        self.element.set_background(rush.canvas, cx);
        div()
            .size_full()
            .child(self.element.clone())
            .into_any_element()
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        // SAFETY: nothing asks anything of it any more. Without this its memory never comes back.
        unsafe { self.view.close() };
    }
}
