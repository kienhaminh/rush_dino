//! A page whose content is a picture, a video, a sound or a board: the content sits on a stage,
//! and its tools float over it in one dock instead of taking a bar from it.

use std::sync::Arc;

use gpui::{
    Div, InteractiveElement as _, IntoElement as _, ObjectFit, ParentElement as _, RenderImage,
    Styled as _, StyledImage as _, div, img, px,
};
use gpui_component::h_flex;

use super::{RushTheme, TYPE_MICRO, TypeScale as _, floating_surface};

/// The room a dock takes from the bottom of its stage: its own height and a gap on each side.
pub const DOCK_CLEARANCE: gpui::Pixels = px(72.0);

/// How much of a stage's own colours reaches the page behind it.
pub(super) const STAGE_LIGHT: f32 = 0.22;

/// The floating row of tools over a stage, centred at its bottom. Fill it with the ordinary
/// 28px controls, groups apart by [`dock_gap`].
pub fn dock(tools: impl IntoIterator<Item = gpui::AnyElement>, rush: &RushTheme) -> Div {
    h_flex()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(16.0))
        .justify_center()
        .child(
            floating_surface(h_flex(), rush)
                .occlude()
                .h(px(40.0))
                .px(px(6.0))
                .gap(px(2.0))
                .items_center()
                .children(tools),
        )
}

/// The hairline between two groups in a [`dock`].
pub fn dock_gap(rush: &RushTheme) -> Div {
    div().mx_1().w(px(1.0)).h(px(16.0)).bg(rush.hair)
}

/// A number in a dock: wide enough that the tools beside it hold still while it changes.
pub fn dock_number(text: String, width: f32, rush: &RushTheme) -> gpui::AnyElement {
    div()
        .min_w(px(width))
        .px_1()
        .flex()
        .justify_center()
        .whitespace_nowrap()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text)
        .into_any_element()
}

/// The light of a stage whose content has no colours of its own (a recording): the app's own,
/// rising from the bottom. `corner` rounds its left corners, as in [`stage_light`].
#[allow(clippy::disallowed_methods)] // The one glow behind a stage; pages take it from here.
pub fn stage_glow(corner: gpui::Pixels, rush: &RushTheme) -> Div {
    let strength = if rush.is_dark { 1.4 } else { 1.0 };
    let rise = |angle: f32, color: gpui::Hsla, strong: f32| {
        div()
            .absolute()
            .inset_0()
            .rounded_l(corner)
            .bg(gpui::linear_gradient(
                angle,
                gpui::linear_color_stop(color.opacity(strong * strength), 0.0),
                gpui::linear_color_stop(color.opacity(0.0), 0.7),
            ))
    };
    div()
        .absolute()
        .inset_0()
        .child(rise(20.0, rush.series.indigo, 0.16))
        .child(rise(320.0, rush.series.magenta, 0.12))
}

/// The page behind a stage, lit by the colours of what the stage shows (`light` is that
/// picture blurred past recognition): strong enough to feel, faint enough that the header's
/// text keeps its contrast. `corner` rounds its left corners: a stage that is the whole page
/// follows the page's own edge against the sidebar.
pub fn stage_light(light: Arc<RenderImage>, corner: gpui::Pixels) -> Div {
    div().absolute().inset_0().child(
        img(gpui::ImageSource::Render(light))
            .size_full()
            .rounded_l(corner)
            .object_fit(ObjectFit::Fill)
            .opacity(STAGE_LIGHT),
    )
}
