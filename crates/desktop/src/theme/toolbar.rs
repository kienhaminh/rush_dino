//! What stands in the header row at the top of a page, drawn the way macOS draws a toolbar: the
//! title bare, and the controls on capsules that float over the page, grouped by what they do.
//! The row has no background of its own.

use gpui::{Div, ElementId, Entity, IntoElement, ParentElement as _, Pixels, Styled, px};
use gpui_component::{
    Icon, IconName, Sizable as _, Size, h_flex,
    input::{Input, InputState},
};

use super::{
    BUTTON_TEXT, CONTROL_HEIGHT, FIELD_TEXT, ICON_MD, RADIUS_PILL, RushTheme, ThemeButton,
    TypeScale as _, primary_button,
};

/// The room between a capsule's edge and the controls on it, the same on every side, so the round
/// ends of both turn around one centre.
pub(super) const TOOLBAR_INSET: Pixels = px(4.0);
/// The one height of everything that stands in a header row: a [`CONTROL_HEIGHT`] control and
/// [`TOOLBAR_INSET`] around it.
pub const TOOLBAR_HEIGHT: Pixels = px(36.0);
/// Side inset of a labelled button as tall as that.
const TOOLBAR_BUTTON_INSET: Pixels = px(14.0);

/// The capsule itself, for a control that is one (a name pill, a search field): opaque, since
/// what scrolls under it cannot be blurred here, and lifted off the page.
pub fn toolbar_face<T: Styled>(control: T, rush: &RushTheme) -> T {
    control
        .h(TOOLBAR_HEIGHT)
        .flex_shrink_0()
        .rounded(RADIUS_PILL)
        .bg(rush.raised)
        .border_1()
        .border_color(rush.hair)
        .shadow(rush.shadow_lift())
}

/// One group of a header row's controls: icon buttons that belong together, never with a labelled
/// one among them ([`toolbar_button`]). Groups stand 8px apart, three at most in a row, and the
/// one that matters most stands last.
pub fn toolbar_group<E: IntoElement>(
    controls: impl IntoIterator<Item = E>,
    rush: &RushTheme,
) -> Div {
    toolbar_face(h_flex(), rush)
        .items_center()
        // The capsule's own 1px edge is part of the inset.
        .p(TOOLBAR_INSET - px(1.0))
        .gap(px(2.0))
        .children(controls)
}

/// A labelled action, or a menu ([`menu_label`]), that stands alone in a header row: the capsule
/// is the button.
pub fn toolbar_button(id: impl Into<ElementId>, rush: &RushTheme) -> ThemeButton {
    let face = |tint| rush.raised.blend(tint);
    let button = ThemeButton::custom_smooth(
        id,
        rush.raised,
        face(rush.tonal),
        face(rush.tonal_press),
        rush.text,
    );
    toolbar_face(button.with_size(Size::XSmall), rush)
        .px(TOOLBAR_BUTTON_INSET)
        .type_size(BUTTON_TEXT)
}

/// The one action a page is there for, in its header row: the whole capsule in the accent colour.
/// It stands last, and a page has one at most.
pub fn toolbar_primary(id: impl Into<ElementId>) -> ThemeButton {
    primary_button(id)
        .h(TOOLBAR_HEIGHT)
        .px(TOOLBAR_BUTTON_INSET)
}

/// The search field of a header row.
pub fn toolbar_search(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    toolbar_face(search_control(editor, rush), rush)
}

/// A search field that stands on its own among other controls or heads a list: a capsule, which
/// tells it from the fields a form fills in.
pub fn search_field(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    search_control(editor, rush)
        .h(CONTROL_HEIGHT)
        .rounded(RADIUS_PILL)
        .bg(rush.tonal)
        .border_0()
}

/// The caret says that a search has the keyboard, as it does in every capsule.
fn search_control(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    Input::new(editor)
        .small()
        .focus_bordered(false)
        .pl(px(10.0))
        .pr_2()
        .gap_1p5()
        .text_size(FIELD_TEXT)
        .cleanable(true)
        .prefix(
            Icon::new(IconName::Search)
                .size(ICON_MD)
                .text_color(rush.icon),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AbsoluteLength, DefiniteLength, Length, div};

    fn height_of(mut control: impl Styled) -> Option<Pixels> {
        match control.style().size.height {
            Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(height)))) => {
                Some(height)
            }
            _ => None,
        }
    }

    // Failure cases: two heights in one header row; ends of a capsule and of the button on it that
    // turn around different centres; a header row too low for what stands in it.
    #[test]
    fn everything_in_a_header_row_is_one_capsule_high() {
        let rush = RushTheme::light();
        assert_eq!(TOOLBAR_HEIGHT, CONTROL_HEIGHT + TOOLBAR_INSET * 2.0);
        assert!(crate::shell::WINDOW_HEADER_HEIGHT >= TOOLBAR_HEIGHT + TOOLBAR_INSET * 2.0);
        for height in [
            height_of(toolbar_face(div(), &rush)),
            height_of(toolbar_group([div()], &rush)),
            height_of(toolbar_button("labelled", &rush)),
            height_of(toolbar_primary("primary")),
        ] {
            assert_eq!(height, Some(TOOLBAR_HEIGHT));
        }
    }

    // Failure case: a page that scrolls under a header control shows through it.
    #[test]
    fn a_capsule_hides_what_scrolls_under_it() {
        for rush in [RushTheme::light(), RushTheme::dark()] {
            for face in [
                rush.raised,
                rush.raised.blend(rush.tonal),
                rush.raised.blend(rush.tonal_press),
            ] {
                assert_eq!(face.a, 1.0);
            }
            assert_eq!(
                toolbar_face(div(), &rush).style().background,
                Some(rush.raised.into())
            );
        }
    }
}
