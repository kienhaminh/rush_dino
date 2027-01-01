//! What stands in the header row at the top of a page: the title and the controls bare on the
//! page, grouped by what they do. The row has no background of its own, and nothing in it a
//! frame.

use gpui::{Div, ElementId, Entity, IntoElement, ParentElement, Pixels, Styled, px};
use gpui_component::{
    Icon, IconName, Sizable as _, h_flex,
    input::{Input, InputState},
};

use super::{
    CONTROL_HEIGHT, FIELD_TEXT, ICON_MD, RADIUS_MD, RushTheme, ThemeButton, primary_button,
    secondary_button,
};

/// The one height of everything that stands in a header row, the same as anywhere else.
pub const TOOLBAR_HEIGHT: Pixels = CONTROL_HEIGHT;

/// What a header row shows and lets press as one (whose chat it is): bare until the pointer is on
/// it, when the caller tints it.
pub fn toolbar_face<T: Styled>(control: T) -> T {
    control.h(TOOLBAR_HEIGHT).flex_shrink_0().rounded(RADIUS_MD)
}

/// One group of a header row's controls: icon buttons that belong together, never with a labelled
/// one among them ([`toolbar_button`]). Groups stand 8px apart, three at most in a row, and the
/// one that matters most stands last.
pub fn toolbar_group<E: IntoElement>(controls: impl IntoIterator<Item = E>) -> Div {
    toolbar_face(h_flex())
        .items_center()
        .gap(px(2.0))
        .children(controls)
}

/// A labelled action, or a menu ([`super::menu_label`]), that stands alone in a header row.
pub fn toolbar_button(id: impl Into<ElementId>) -> ThemeButton {
    secondary_button(id).flex_shrink_0()
}

/// The one action a page is there for, in its header row. It stands last, and a page has one at
/// most.
pub fn toolbar_primary(id: impl Into<ElementId>) -> ThemeButton {
    primary_button(id).flex_shrink_0()
}

/// A row of tools that floats over content (a stage, a board, a web page). The pointer never
/// reaches what lies under it.
pub(crate) fn floating_toolbar(row: impl IntoElement, rush: &RushTheme, opacity: f32) -> Div {
    use gpui::{InteractiveElement as _, div};
    super::capsule_surface(div().relative(), rush)
        .opacity(opacity)
        .child(div().occlude().child(row))
}

/// The search field of a header row.
pub fn toolbar_search(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    search_field(editor, rush).w_full()
}

/// A search field that stands on its own among other controls or heads a list. The caret says that
/// it has the keyboard.
pub fn search_field(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    // Input::h only sizes multiline editors. Set the single-line frame itself.
    Styled::h(Input::new(editor).small(), CONTROL_HEIGHT)
        .focus_bordered(false)
        .pl(px(8.0))
        .pr_2()
        .gap_1p5()
        .text_size(FIELD_TEXT)
        .cleanable(true)
        .prefix(
            Icon::new(IconName::Search)
                .size(ICON_MD)
                .text_color(rush.icon),
        )
        .rounded(RADIUS_MD)
        .bg(rush.tonal)
        .border_0()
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

    // Failure cases: two heights in one header row, or a frame around what stands in it.
    #[test]
    fn toolbar_controls_share_control_height_and_bare_group_style() {
        for height in [
            height_of(toolbar_face(div())),
            height_of(toolbar_group([div()])),
            height_of(toolbar_button("labelled")),
            height_of(toolbar_primary("primary")),
        ] {
            assert_eq!(height, Some(CONTROL_HEIGHT));
        }
        let mut group = toolbar_group([div()]);
        let style = group.style();
        assert!(style.background.is_none() && style.box_shadow.is_none());
        assert!(style.border_color.is_none());
    }
}
