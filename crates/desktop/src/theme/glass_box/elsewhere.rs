//! Without the system's glass there is no clear window. A test may pretend, to look at what one
//! would show.

use gpui::{AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Pixels, Size, Window};
use gpui_component::Root;

#[cfg(test)]
#[derive(Default)]
pub(super) struct Pretended;

#[cfg(test)]
impl gpui::Global for Pretended {}

#[cfg(test)]
pub(super) fn has_glass(cx: &App) -> bool {
    cx.has_global::<Pretended>()
}

#[cfg(not(test))]
pub(super) fn has_glass(_: &App) -> bool {
    false
}

pub(super) fn open(
    page: &Window,
    cx: &mut App,
    build: impl FnOnce(Native, &mut App) -> AnyView,
) -> Option<AnyWindowHandle> {
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
            gpui::Point::default(),
            page.viewport_size(),
        ))),
        focus: false,
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        let pane = build(Native, cx);
        cx.new(|cx| Root::new(pane, window, cx))
    })
    .ok()
    .map(Into::into)
}

pub(super) struct Native;

impl Native {
    pub(super) fn cover(&self, _: Size<Pixels>, _: &App) {}

    pub(super) fn cut(&self, _: Bounds<Pixels>, _: Pixels, _: Size<Pixels>, _: bool, _: &App) {}

    pub(super) fn lift(&self, _: &App) {}

    pub(super) fn leave(&self) {}
}
