//! Without the system's glass there is no button of its own.

use std::convert::Infallible;

use futures::channel::mpsc::UnboundedSender;
use gpui::{App, Window};

use super::Look;

pub(super) fn has_glass(_: &App) -> bool {
    false
}

pub(super) struct Native(Infallible);

impl Native {
    pub(super) fn new(_: &Window, _: UnboundedSender<()>, _: &App) -> Option<Self> {
        None
    }

    pub(super) fn lie(&self, _: &Look) {
        match self.0 {}
    }

    pub(super) fn hide(&self) {
        match self.0 {}
    }

    pub(super) fn leave(&self) {
        match self.0 {}
    }
}
