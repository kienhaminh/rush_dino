//! What stands in the header row at the top of a page, drawn the way macOS draws a toolbar: the
//! title bare, and the controls on capsules that float over the page, grouped by what they do.
//! The row has no background of its own.

use gpui::{
    Div, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement, ParentElement, Pixels,
    Styled, div, prelude::FluentBuilder as _, px,
};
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

/// Positions the page background below all toolbar capsules and above the sidebar glass.
/// Call once on the main content column, including any split browser.
pub fn toolbar_page(page: Div, rush: &RushTheme) -> Div {
    let page = page.relative();
    if !rush.native_toolbar {
        return page.bg(rush.canvas);
    }
    let background = rush.canvas;
    page.child(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                #[cfg(target_os = "macos")]
                crate::toolbar_glass::layout(bounds, background, window, cx);
                #[cfg(not(target_os = "macos"))]
                let _ = (bounds, background, window, cx);
            },
        )
        .absolute()
        .inset_0(),
    )
}

/// A layout probe for the system material. It has no hit target or paint of its own.
pub(super) fn material(id: ElementId, dark: bool, tint: Option<Hsla>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            #[cfg(target_os = "macos")]
            crate::toolbar_glass::draw(id, bounds, dark, tint, window, cx);
            #[cfg(not(target_os = "macos"))]
            let _ = (id, bounds, dark, tint, window, cx);
        },
    )
    .absolute()
    .inset_0()
}

fn opaque<T: Styled>(control: T, rush: &RushTheme) -> T {
    control
        .h(TOOLBAR_HEIGHT)
        .flex_shrink_0()
        .rounded(RADIUS_PILL)
        .bg(rush.raised)
        .border_1()
        .border_color(rush.hair)
        .shadow(rush.shadow_lift())
}

/// The fallback's edge occupies a pixel inside the standard four-point inset.
pub(crate) fn toolbar_padding(rush: &RushTheme) -> Pixels {
    if rush.native_toolbar {
        TOOLBAR_INSET
    } else {
        TOOLBAR_INSET - px(1.0)
    }
}

/// The system owns the capsule. GPUI keeps the foreground, hit testing and focus.
#[track_caller]
pub fn toolbar_face<T: Styled + ParentElement>(control: T, rush: &RushTheme) -> T {
    if !rush.native_toolbar {
        return opaque(control, rush);
    }
    control
        .relative()
        .h(TOOLBAR_HEIGHT)
        .flex_shrink_0()
        .rounded(RADIUS_PILL)
        .child(material(
            ElementId::CodeLocation(*std::panic::Location::caller()),
            rush.is_dark,
            None,
        ))
}

/// Toolbar actions on a glass sidebar or a navigation trail. Their ordinary fallback
/// stays bare, as these controls already sit on the frame or beside a page title.
#[track_caller]
pub fn toolbar_navigation(row: Div, rush: &RushTheme) -> Div {
    if rush.native_toolbar {
        toolbar_face(row, rush)
            .flex_shrink_1()
            .px(toolbar_padding(rush))
    } else {
        row
    }
}

/// One group of a header row's controls: icon buttons that belong together, never with a labelled
/// one among them ([`toolbar_button`]). Groups stand 8px apart, three at most in a row, and the
/// one that matters most stands last.
#[track_caller]
pub fn toolbar_group<E: IntoElement>(
    controls: impl IntoIterator<Item = E>,
    rush: &RushTheme,
) -> Div {
    toolbar_face(h_flex(), rush)
        .items_center()
        .p(toolbar_padding(rush))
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
    opaque(button.with_size(Size::XSmall), rush)
        .on_toolbar()
        .px(TOOLBAR_BUTTON_INSET)
        .type_size(BUTTON_TEXT)
}

/// The one action a page is there for, in its header row: the whole capsule in the accent colour.
/// It stands last, and a page has one at most.
pub fn toolbar_primary(id: impl Into<ElementId>) -> ThemeButton {
    primary_button(id)
        .on_toolbar()
        .h(TOOLBAR_HEIGHT)
        .px(TOOLBAR_BUTTON_INSET)
}

/// A floating control over content. The foreground hitbox sits above the native
/// material so the page keeps its hover, keyboard focus and pointer handling.
#[track_caller]
pub(crate) fn floating_toolbar(row: impl IntoElement, rush: &RushTheme, opacity: f32) -> Div {
    let surface = div().relative();
    #[cfg(target_os = "macos")]
    let surface = if rush.native_toolbar {
        surface.child(crate::toolbar_glass::FloatingMaterial {
            id: ElementId::CodeLocation(*std::panic::Location::caller()),
            dark: rush.is_dark,
            opacity,
            fallback: rush.raised,
        })
    } else {
        super::capsule_surface(surface, rush)
    };
    #[cfg(not(target_os = "macos"))]
    let surface = super::capsule_surface(surface, rush);
    surface.opacity(opacity).child(div().occlude().child(row))
}

/// The search field of a header row.
pub fn toolbar_search(editor: &Entity<InputState>, rush: &RushTheme) -> Div {
    toolbar_search_with(editor, rush, |input| input)
}

/// A toolbar search field with page-specific accessories inside the same glass.
pub fn toolbar_search_with(
    editor: &Entity<InputState>,
    rush: &RushTheme,
    customize: impl FnOnce(Input) -> Input,
) -> Div {
    let input = customize(search_control(editor, rush));
    div()
        .relative()
        .w_full()
        .h(TOOLBAR_HEIGHT)
        .when(rush.native_toolbar, |d| {
            d.child(material(
                ("toolbar-search", editor.entity_id()).into(),
                rush.is_dark,
                None,
            ))
        })
        .child(if rush.native_toolbar {
            // Input::h only sizes multiline editors. Set the single-line frame itself.
            Styled::h(input.appearance(false), TOOLBAR_HEIGHT)
                .w_full()
                .rounded(RADIUS_PILL)
                .bg(gpui::transparent_black())
        } else {
            opaque(input, rush)
        })
}

/// A search field that stands on its own among other controls or heads a list: a capsule, which
/// tells it from the fields a form fills in.
pub fn search_field(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    Styled::h(search_control(editor, rush), CONTROL_HEIGHT)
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

    #[test]
    fn glass_has_no_opaque_face_or_extra_edge() {
        for mut rush in [RushTheme::light(), RushTheme::dark()] {
            let fallback = toolbar_padding(&rush);
            rush.native_toolbar = true;
            let mut group = toolbar_group([div()], &rush);
            assert_eq!(toolbar_padding(&rush), fallback + px(1.0));
            assert!(group.style().background.is_none());
            assert!(group.style().box_shadow.is_none());
            assert_eq!(height_of(group), Some(TOOLBAR_HEIGHT));
            assert!(toolbar_page(div(), &rush).style().background.is_none());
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
