//! For a test: what the system's button would have been told, and a way to press it.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::mpsc::UnboundedSender;
use gpui::{App, Window};

use super::Look;

#[derive(Clone, Default)]
pub(super) struct Native {
    pub(super) shown: Rc<RefCell<Option<Look>>>,
    pub(super) pressed: Rc<RefCell<Option<UnboundedSender<()>>>>,
}

/// Set it, and there is glass.
impl gpui::Global for Native {}

pub(super) fn has_glass(cx: &App) -> bool {
    cx.has_global::<Native>()
}

impl Native {
    pub(super) fn new(_: &Window, pressed: UnboundedSender<()>, cx: &App) -> Option<Self> {
        let native = cx.global::<Self>().clone();
        *native.pressed.borrow_mut() = Some(pressed);
        Some(native)
    }

    pub(super) fn lie(&self, look: &Look) {
        *self.shown.borrow_mut() = Some(look.clone());
    }

    pub(super) fn hide(&self) {
        *self.shown.borrow_mut() = None;
    }

    pub(super) fn leave(&self) {
        self.hide();
        *self.pressed.borrow_mut() = None;
    }
}
