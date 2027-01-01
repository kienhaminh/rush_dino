//! The one dialog build: every dialog is the shared gpui-component `Dialog`, centred, at one of
//! three widths, on the raised surface, with a 15px title and a footer whose action sits on the
//! right, after Cancel. With a Cancel there is no close button: both would say the same. A confirmation is that dialog with a sentence and a red
//! action.

use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, ParentElement, Pixels, SharedString, Styled,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{WindowExt as _, dialog::Dialog, h_flex, v_flex};

use super::TypeScale as _;
use super::{
    ActiveRushTheme as _, FIELD_INSET, RADIUS_CAPSULE, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    ThemeButton, destructive_button, dialog_entrance, dialog_surface, field_look, primary_button,
    secondary_button, toolbar_title,
};

/// A confirmation or a one-field form.
pub const DIALOG_WIDTH_SM: Pixels = px(360.0);
/// A short form or a panel of a few rows.
pub const DIALOG_WIDTH_MD: Pixels = px(440.0);
/// A form with a long text field or a list beside its form.
pub const DIALOG_WIDTH_LG: Pixels = px(560.0);

/// How wide a dialog is. Viewers of long data (a trace, a context) pass their own width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DialogWidth {
    Small,
    Medium,
    Large,
    Viewer(Pixels),
}

impl DialogWidth {
    pub fn px(self) -> Pixels {
        match self {
            Self::Small => DIALOG_WIDTH_SM,
            Self::Medium => DIALOG_WIDTH_MD,
            Self::Large => DIALOG_WIDTH_LG,
            Self::Viewer(width) => width,
        }
    }
}

/// Frames a shared `Dialog` the one way: centred in the window, at `width`, 20px side and 16px
/// top/bottom padding, on `raised`, entering with [`dialog_entrance`]. Return never closes it
/// on its own (that would drop what was typed); a form that saves on Return sets `on_ok` after
/// this, returning `false`.
pub fn dialog_frame(dialog: Dialog, width: DialogWidth, cx: &App) -> Dialog {
    dialog
        .on_ok(|_, _, _| false)
        .w(width.px())
        .centered()
        .px_5()
        .py_4()
        .entrance(dialog_entrance())
        .map(|d| dialog_surface(d, cx.rush_theme()))
}

/// A dialog's title: 15px medium, one line that truncates.
pub fn dialog_title(text: impl Into<SharedString>) -> Div {
    toolbar_title(div()).min_w_0().truncate().child(text.into())
}

/// Puts `title` (a [`dialog_title`], or a row that holds one) over a dialog's content, 12px above
/// it. A confirmation sets its title directly: its question and its sentence read as one.
pub fn titled(dialog: Dialog, title: impl IntoElement) -> Dialog {
    // The dialog itself leaves 8px under a title.
    dialog.title(div().w_full().pb_1().child(title))
}

/// A dialog's footer row: what it holds sits at the right end, 8px apart. Put [`cancel_button`]
/// before the action.
pub fn dialog_footer() -> Div {
    h_flex().w_full().items_center().justify_end().gap_2()
}

/// Leaves a dialog or a form as things were. A button like any other, as macOS has it, so it is
/// found at once beside the action.
pub fn cancel_button(id: impl Into<ElementId>) -> ThemeButton {
    secondary_button(id).label("Cancel")
}

/// A labelled field in a form: the label (13/18 medium, `text`) on its own line above the
/// control, 6px apart. Forms stack these 12px apart on the page or dialog surface.
pub fn form_field(
    label: impl Into<SharedString>,
    control: impl IntoElement,
    rush: &RushTheme,
) -> Div {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(form_label(label, rush))
        .child(control)
}

/// A grid of picks in a form (a bot's shape, its skin colour): `columns` equal cells to a row,
/// 4px apart, spanning the field's full width so its edges line up with the fields above and
/// the footer below. Each cell fills its slot (`.w_full()`); a short last row keeps the columns.
pub fn choice_grid(columns: usize, cells: impl IntoIterator<Item = AnyElement>) -> Div {
    choice_grid_with_gap(columns, px(4.0), cells)
}

/// A choice grid with equal horizontal and vertical spacing for larger items.
pub fn choice_grid_with_gap(
    columns: usize,
    gap: Pixels,
    cells: impl IntoIterator<Item = AnyElement>,
) -> Div {
    let mut cells = cells.into_iter().map(Some).collect::<Vec<_>>();
    let mut grid = v_flex().w_full().gap(gap);
    for row in choice_grid_rows(cells.len(), columns) {
        grid = grid.child(
            h_flex()
                .w_full()
                .gap(gap)
                .children(row.into_iter().map(|slot| {
                    let cell = div().flex_1().min_w_0();
                    match slot.and_then(|index| cells[index].take()) {
                        Some(element) => cell.child(element),
                        None => cell,
                    }
                })),
        );
    }
    grid
}

/// Which cell sits in each slot of a [`choice_grid`]: rows of `columns` slots, the last one
/// padded with empty slots so every column keeps its width.
pub(crate) fn choice_grid_rows(count: usize, columns: usize) -> Vec<Vec<Option<usize>>> {
    let columns = columns.max(1);
    (0..count.div_ceil(columns))
        .map(|row| {
            (0..columns)
                .map(|column| Some(row * columns + column).filter(|&index| index < count))
                .collect()
        })
        .collect()
}

/// A command to copy and run in a terminal (an install or a sign-in): read-only mono text on a
/// field's face, wrapping when long, with `copy` (an `action_icon`) at its end.
pub fn command_field(
    command: impl Into<SharedString>,
    copy: impl IntoElement,
    rush: &RushTheme,
) -> Div {
    // Round about the button at its end, and still so when the command takes several lines.
    field_look(h_flex().w_full(), rush)
        .p(px(3.0))
        .pl(FIELD_INSET)
        .gap_2()
        .items_center()
        .rounded(RADIUS_CAPSULE)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(crate::platform::fonts::MONO_FONT_FAMILY)
                .type_size(TYPE_MICRO)
                .text_color(rush.text)
                .child(command.into()),
        )
        .child(copy)
}

/// A form field's label alone (13/18 medium, `text`), for a field that keeps an action on the
/// label's line. Use [`form_field`] for a label with no action.
pub fn form_label(label: impl Into<SharedString>, rush: &RushTheme) -> Div {
    div()
        .type_size(TYPE_SECONDARY)
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rush.text)
        .child(label.into())
}

/// The question a confirmation asks before a change that is hard to take back.
pub struct Confirm {
    pub title: SharedString,
    pub body: SharedString,
    /// The action's label: a specific verb ("Remove", "Block Chat"), never "OK".
    pub action: SharedString,
    /// Red for a removal or anything that loses work; else the indigo primary.
    pub destructive: bool,
}

/// Asks [`Confirm`] in a small centred dialog. Only the action button runs `on_confirm`;
/// Cancel, Escape and the backdrop keep things as they are.
pub fn confirm_dialog(
    confirm: Confirm,
    on_confirm: impl Fn(&mut Window, &mut App) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let on_confirm = on_confirm.clone();
        let action = if confirm.destructive {
            destructive_button("confirm-action")
        } else {
            primary_button("confirm-action")
        };
        dialog_frame(
            dialog.title(dialog_title(confirm.title.clone())),
            DialogWidth::Medium,
            cx,
        )
        .close_button(false)
        .child(div().prose_size(TYPE_SECONDARY).child(confirm.body.clone()))
        .footer(
            dialog_footer()
                .child(
                    cancel_button("confirm-cancel")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    action
                        .label(confirm.action.clone())
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            on_confirm(window, cx);
                        }),
                ),
        )
    });
}
