//! A list to choose from that is too long for a menu, or that a search goes over. Its lines are a
//! menu's: a mark before the choice in force, headings between groups, and one highlight, which
//! the pointer and the arrow keys share.

use gpui::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Stateful, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{
    CONTROL_HEIGHT, ICON_LG, ICON_MD, RADIUS_MD, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    TypeScale as _,
};

/// Every line of such a list, its headings too, so that a list can be any number of them long.
pub const OPTION_HEIGHT: Pixels = CONTROL_HEIGHT;

/// A line with `mark` in the narrow column that leads them all, and its text after it.
fn line(mark: Option<AnyElement>) -> Div {
    h_flex()
        .w_full()
        .h(OPTION_HEIGHT)
        .flex_shrink_0()
        .px_2()
        .gap_1p5()
        .items_center()
        .child(
            h_flex()
                .size(ICON_LG)
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .children(mark),
        )
}

/// A choice. The caller adds what follows its name, and moves the highlight to the line that the
/// pointer or a key is on.
pub fn option_row(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    chosen: bool,
    highlighted: bool,
    rush: &RushTheme,
) -> Stateful<Div> {
    let mark = chosen.then(|| option_mark(KitIcon::Check, rush).into_any_element());
    option_led(id, mark, label, highlighted, rush)
}

/// [`option_row`] for a line that acts instead of choosing, with an icon in place of the mark.
pub fn option_led(
    id: impl Into<ElementId>,
    mark: Option<AnyElement>,
    label: impl IntoElement,
    highlighted: bool,
    rush: &RushTheme,
) -> Stateful<Div> {
    line(mark)
        .id(id)
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text)
        .when(highlighted, |row| row.bg(rush.tonal_hover))
        .child(div().min_w_0().truncate().child(label))
}

/// The mark of a choice in force, or the icon of a line that acts.
pub fn option_mark(icon: impl Into<Icon>, rush: &RushTheme) -> Icon {
    icon.into().size(ICON_MD).text_color(rush.icon)
}

/// What a line says at its end, quieter than its name.
pub fn option_note(text: impl Into<SharedString>, rush: &RushTheme) -> Div {
    div()
        .flex_1()
        .min_w(px(0.0))
        .pl_2()
        .text_right()
        .truncate()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.into())
}

/// Names the group of lines under it, with the group's own logo in the column of the marks.
pub fn option_heading(
    mark: Option<AnyElement>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> Div {
    line(mark).child(
        div()
            .flex_shrink_0()
            .max_w_full()
            .truncate()
            .type_size(TYPE_MICRO)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rush.text_subtle)
            .child(label.into()),
    )
}
