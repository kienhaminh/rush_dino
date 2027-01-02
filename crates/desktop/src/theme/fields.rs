use gpui::{
    AnyElement, App, Div, ElementId, Entity, Focusable as _, Hsla, InteractiveElement as _,
    IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, Sizable, Size, ThemeStyled as _,
    color_picker::{ColorPickerState, ColorSelect},
    h_flex,
    input::{AnyInputState, Input, InputState, Textarea, TextareaState},
};
use gpui_kit_assets::IconName as KitIcon;

use super::ThemeButton;
use super::controls::{secondary_button, sized};
use super::palette::{ActiveRushTheme as _, RushTheme};
use super::tokens::{
    AREA_INSET, BUTTON_INSET, CONTROL_HEIGHT, FIELD_INSET, FIELD_TEXT, ICON_MD, ICON_SM,
    RADIUS_CAPSULE, RADIUS_LG, RADIUS_MD, RADIUS_SM, TYPE_SECONDARY,
};

/// A custom input frame. It reserves its edge at rest and paints it when the editor has focus.
#[derive(IntoElement)]
pub struct EmbeddedField<T: Styled + IntoElement + 'static> {
    frame: T,
    editor: AnyInputState,
    floating: bool,
}

impl<T: Styled + IntoElement + 'static> EmbeddedField<T> {
    pub fn new(frame: T, editor: impl Into<AnyInputState>) -> Self {
        Self {
            frame,
            editor: editor.into(),
            floating: false,
        }
    }

    pub fn floating(mut self) -> Self {
        self.floating = true;
        self
    }
}

impl<T: Styled + IntoElement + 'static> gpui::RenderOnce for EmbeddedField<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = *cx.rush_theme();
        if !self.floating {
            let focused = self.editor.focus_handle(cx).is_focused(window);
            return self
                .frame
                .border_1()
                .when(focused, |frame| frame.border_color(rush.focus_edge()))
                .into_any_element();
        }
        self.frame
            .border_1()
            .border_color(rush.hair2)
            .shadow(rush.shadow_lift())
            .into_any_element()
    }
}

/// The one-row box to write in on a small panel: a capsule set into its ground, without an edge
/// or a shadow. The caret says that it has the keyboard.
pub fn capsule_field<T: Styled>(frame: T, rush: &RushTheme) -> T {
    frame.rounded(RADIUS_CAPSULE).bg(rush.fill)
}

/// Standard single-line field, the one control size: forms, dialogs and inspectors alike. An edge
/// comes with focus only.
pub fn field_control<T: Styled + Sizable>(control: T, rush: &RushTheme) -> T {
    field_look(field_size(control), rush).rounded(RADIUS_MD)
}

fn field_size<T: Styled + Sizable>(control: T) -> T {
    control
        .with_size(Size::Small)
        .h(CONTROL_HEIGHT)
        .px(FIELD_INSET)
        .gap_1p5()
        .text_size(FIELD_TEXT)
}

/// The face without a corner. The edge is there all the time, so the text stays in place when
/// focus or an error colors it.
pub(super) fn field_look<T: Styled>(control: T, rush: &RushTheme) -> T {
    control
        .bg(rush.field_face())
        .border_1()
        .border_color(gpui::transparent_black())
}

/// A field for text of any length that sits among [`field_control`]s: it grows with its lines,
/// and looks like them while it holds one.
pub fn growing_field(control: Textarea, rush: &RushTheme) -> Textarea {
    field_look(control.small().py(px(1.0)).px(AREA_INSET), rush)
        .rounded(RADIUS_LG)
        .text_size(FIELD_TEXT)
}

/// The input owns the spacing on both sides of its search icon and clear button: a search that
/// heads a list or popover.
pub fn embedded_search(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    field_size(Input::new(editor))
        .appearance(false)
        .cleanable(true)
        .prefix(
            Icon::new(KitIcon::Search)
                .size(crate::theme::ICON_MD)
                .text_color(rush.icon),
        )
}

/// Says that a button opens a list of choices and shows the one that is on. A button whose menu
/// only acts has no mark, or the crate's own caret.
pub fn choice_mark(rush: &RushTheme) -> Icon {
    Icon::new(KitIcon::ChevronsUpDown)
        .size(ICON_SM)
        .text_color(rush.icon)
}

/// A choice that fills in a form, faced like a button as macOS has its pop-up buttons: what is
/// chosen now, then a [`choice_mark`] at the end. Add `.dropdown_menu(..)`.
pub fn select_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    select_button_led(id, None, label, rush)
}

/// A [`select_button`] with something small before its choice, such as a [`swatch`].
pub fn select_button_led(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    sized(ThemeButton::secondary(id)).child(select_choice(lead, label, rush))
}

fn select_choice(
    lead: Option<AnyElement>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .gap_1p5()
        .items_center()
        // A button sets its own text size, a step below that of the fields beside it.
        .text_size(FIELD_TEXT)
        .children(lead)
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .child(choice_mark(rush))
}

/// Any color, chosen from a palette or by its hex value, faced like a [`select_button`] with a
/// [`swatch`]. `featured` come first in the palette. The crate's own field is shorter than the
/// controls beside it, so it lies over this face unseen, and takes the pointer and the keyboard.
pub fn color_select(
    state: &Entity<ColorPickerState>,
    featured: Vec<Hsla>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
    window: &Window,
    cx: &App,
) -> Div {
    let color = state.read(cx).value();
    let marked =
        window.last_input_was_keyboard() && state.read(cx).focus_handle(cx).is_focused(window);
    let field = ColorSelect::new(state)
        .small()
        .featured_colors(featured)
        .accessibility_label(label)
        .opacity(0.);
    div()
        .relative()
        .w_full()
        .child(
            h_flex()
                .h(CONTROL_HEIGHT)
                .px(BUTTON_INSET)
                .rounded(RADIUS_MD)
                .bg(rush.tonal)
                .text_size(FIELD_TEXT)
                .text_color(rush.text)
                .when(marked, |this| this.focus_ring_style(window, cx))
                .child(select_choice(
                    color.map(|color| swatch(color, rush).into_any_element()),
                    color.map_or("None".into(), |color| color_text(color).to_uppercase()),
                    rush,
                )),
        )
        .child(
            h_flex()
                .absolute()
                .inset_0()
                .items_end()
                .child(field.w_full()),
        )
}

/// A color as a file holds it: `#4f46e5`, with two more digits when it lets through what is
/// behind it. The crate's `to_hex` cuts each part down, so many colors come out one step darker.
pub fn color_text(color: Hsla) -> String {
    let text = crate::runtime::sandbox::css(color);
    text.strip_suffix("ff")
        .filter(|short| short.len() == 7)
        .map_or(text.clone(), str::to_owned)
}

/// A color of the user's work, as large as an icon beside its name. The edge keeps one that is
/// close to the surface in sight.
pub fn swatch(color: Hsla, rush: &RushTheme) -> Div {
    div()
        .size(ICON_MD)
        .flex_shrink_0()
        .rounded(RADIUS_SM)
        .border_1()
        .border_color(rush.hair2)
        .bg(color)
}

/// A button that opens a menu to choose from (a filter, a period): its current choice on the
/// secondary face, then a [`choice_mark`] at the end. A choice that fills in a form is a
/// [`select_button`]. Add `.dropdown_menu(..)`.
pub fn menu_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    secondary_button(id).child(menu_label(label.into(), rush))
}

/// What a button that opens a menu reads: its current choice, then a [`choice_mark`].
pub fn menu_label(choice: impl IntoElement, rush: &RushTheme) -> Div {
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_center()
        .child(div().min_w_0().truncate().child(choice))
        .child(choice_mark(rush))
}

/// Marks a field whose value stopped a save: its edge turns `danger`, focused or not, until the
/// next try. The message goes in an [`error_line`]; the edge only points at the field.
pub fn field_invalid<T: FieldControl>(control: T, invalid: bool, rush: &RushTheme) -> T {
    if invalid {
        control.keep_edge_on_focus().border_color(rush.danger)
    } else {
        control
    }
}

/// A field whose edge [`field_invalid`] can mark without focus repainting it.
pub trait FieldControl: Styled {
    /// Stops focus from repainting the edge, so a marked edge stays (see [`field_invalid`]).
    fn keep_edge_on_focus(self) -> Self
    where
        Self: Sized,
    {
        self
    }
}

impl FieldControl for Input {
    fn keep_edge_on_focus(self) -> Self {
        self.focus_bordered(false)
    }
}

impl FieldControl for Textarea {}

/// A form textarea shares the single-line text inset and grows to fit its rows.
pub fn field_area(editor: &Entity<TextareaState>, rush: &RushTheme) -> Div {
    area_frame(editor, style_field_area(Textarea::new(editor), rush))
}

/// [`field_area`] whose edge turns `danger` while `invalid` (see [`field_invalid`]).
pub fn field_area_invalid(editor: &Entity<TextareaState>, invalid: bool, rush: &RushTheme) -> Div {
    area_frame(
        editor,
        field_invalid(style_field_area(Textarea::new(editor), rush), invalid, rush),
    )
}

fn area_frame(editor: &Entity<TextareaState>, field: Textarea) -> Div {
    let editor = editor.clone();
    div()
        .w_full()
        .child(field)
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            // The editor places the caret. Its surrounding padding should also take focus.
            let input = editor.read(cx).presentation();
            if !input.is_disabled() {
                input.focus_handle().focus(window, cx);
            }
        })
}

pub(super) fn style_field_area<T: Styled + Sizable>(control: T, rush: &RushTheme) -> T {
    // The small editor already adds part of the padding.
    let frame = control
        .small()
        .py(px(8.0) - Size::Small.input_py())
        .px(AREA_INSET);
    field_look(frame, rush)
        .rounded(RADIUS_LG)
        .text_size(TYPE_SECONDARY)
}
