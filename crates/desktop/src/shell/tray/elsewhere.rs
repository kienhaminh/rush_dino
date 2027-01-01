//! Only macOS has a menu bar to stand in. Elsewhere there is never an icon, so nothing else here
//! runs either; the panel still draws, for captures.

use std::convert::Infallible;

use futures::channel::mpsc::UnboundedSender;
use gpui::Window;

use super::{Event, Glyph, Look, Outline, Rect, Spot};

pub struct StatusItem(Infallible);

impl StatusItem {
    pub fn new(_: UnboundedSender<Event>, _: Vec<(Glyph, [Vec<u8>; 2])>) -> Option<Self> {
        None
    }

    pub fn show(&self, _: &Look) {
        match self.0 {}
    }

    pub fn set_open(&self, _: bool) {
        match self.0 {}
    }

    pub fn spot(&self) -> Option<Spot> {
        match self.0 {}
    }

    pub fn frame(&self) -> Option<Rect> {
        match self.0 {}
    }
}

pub struct ClickAway(Infallible);

impl ClickAway {
    pub fn watch(_: UnboundedSender<Event>) -> Option<Self> {
        None
    }
}

pub struct HotKey(Infallible);

impl HotKey {
    pub fn register(_: UnboundedSender<Event>) -> Option<Self> {
        None
    }
}

#[derive(Clone)]
pub struct NativeWindow(Infallible);

impl NativeWindow {
    pub fn of(_: &Window) -> Option<Self> {
        None
    }

    pub fn become_panel(&self) {
        match self.0 {}
    }

    pub fn undress(&self) {
        match self.0 {}
    }

    pub fn hide(&self) {
        match self.0 {}
    }

    pub fn show_with_keys(&self) {
        match self.0 {}
    }

    pub fn take_free_keys(&self) {
        match self.0 {}
    }

    pub fn place(&self, _: Rect) {
        match self.0 {}
    }

    pub fn unminimize(&self) {
        match self.0 {}
    }

    pub fn is_fullscreen(&self) -> bool {
        match self.0 {}
    }

    pub async fn leave_fullscreen(&self, _at_most: impl Future<Output = ()>) {
        match self.0 {}
    }
}

#[derive(Clone)]
pub struct Glass(Infallible);

impl Glass {
    pub fn offered() -> Option<Self> {
        None
    }

    pub fn lie_under(&self, _: &NativeWindow, _: bool) {
        match self.0 {}
    }

    pub fn take_shape(&self, _: &Outline) {
        match self.0 {}
    }
}
