use gpui::{
    AnyElement, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement, SharedString,
    Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::theme::TypeScale as _;
use crate::theme::{
    self, CONTROL_HEIGHT, GROUP_INSET, RushTheme, SmoothDiv, SmoothHoverExt as _, TYPE_MICRO,
    TYPE_SECONDARY, detail_heading, grouped_rows, line_height,
};

pub use crate::theme::{DotTone, status_dot};

/// Space between a page's title and its groups, and between groups.
pub const GROUP_GAP: gpui::Pixels = px(28.0);

pub fn page_header(title: impl Into<SharedString>, rush: &RushTheme) -> Div {
    theme::page_title(crate::shell::window_drag(div()))
        .text_color(rush.text)
        .child(title.into())
}

/// A page title with the page's own actions (refresh, search) at the right end of its line,
/// like Metrics.
pub fn page_title_row(
    title: impl Into<SharedString>,
    actions: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_4()
        .child(page_header(title, rush))
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .children(actions),
        )
}

/// A section of settings on one sheet ([`grouped_rows`]), optionally headed by a title and action.
pub fn settings_group(
    title: Option<&str>,
    trailing: Option<AnyElement>,
    footer: Option<&str>,
    content: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    settings_section(title, trailing, footer, grouped_rows(content, rush), rush)
}

/// The heading and note of a [`settings_group`] around a body that is no list of rows. A form
/// stands on the page itself, never on a sheet; inset its body by [`GROUP_INSET`].
pub fn settings_section(
    title: Option<&str>,
    trailing: Option<AnyElement>,
    footer: Option<&str>,
    body: impl IntoElement,
    rush: &RushTheme,
) -> Div {
    let mut outer = v_flex().w_full().gap_2();

    if title.is_some() || trailing.is_some() {
        outer = outer.child(
            h_flex()
                .px(GROUP_INSET)
                .min_h(CONTROL_HEIGHT)
                .items_center()
                .justify_between()
                .gap_2()
                .when_some(title, |this, label| {
                    this.child(detail_heading(label.to_owned(), rush))
                })
                .when_some(trailing, |this, b| this.child(b)),
        );
    }

    outer = outer.child(body);

    if let Some(foot) = footer {
        outer = outer.child(
            div()
                .px(GROUP_INSET)
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(foot.to_owned()),
        );
    }

    outer
}

/// Shortest settings row: one line of text beside a 24px control.
pub const ROW_MIN_HEIGHT: gpui::Pixels = px(48.0);

/// Space above and below a settings row's text, and between its label and the lines under it.
const ROW_PADDING_Y: gpui::Pixels = px(12.0);
const ROW_LINE_GAP: gpui::Pixels = px(4.0);

/// An item row's height (one with a logo or mark: an account, a CLI, a device): its label over one
/// status line. An item row keeps it whether or not it shows a status, so the rows of a list line
/// up and a status that comes or goes (Installing, Install failed) never moves the rows below.
pub fn item_row_min_height() -> gpui::Pixels {
    line_height(TYPE_SECONDARY) + ROW_LINE_GAP + line_height(TYPE_MICRO) + ROW_PADDING_Y * 2.0
}

/// What stands on a group's sheet in place of its rows: that they load, that there are none, or an
/// error with its retry. As tall as a row, so the sheet keeps its shape when they arrive.
pub fn line_row(line: impl IntoElement) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(ROW_MIN_HEIGHT)
        .py_2()
        .child(div().flex_1().min_w_0().child(line))
        .into_any_element()
}

pub fn settings_row(
    label: impl Into<SharedString>,
    status: Option<AnyElement>,
    detail: Option<String>,
    trailing: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    settings_row_with_leading(None, label, status, detail, trailing, rush)
}

/// Settings row (min 48px; with a `leading` logo or mark, [`item_row_min_height`]): label 13px
/// `text`, then at most a one-line status (dot, state and detail, see [`status_line`]) and a 12px
/// `textSubtle` detail that may wrap, trailing controls on the right.
pub fn settings_row_with_leading(
    leading: Option<AnyElement>,
    label: impl Into<SharedString>,
    status: Option<AnyElement>,
    detail: Option<String>,
    trailing: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    let min_height = if leading.is_some() {
        item_row_min_height()
    } else {
        ROW_MIN_HEIGHT
    };
    let mut left_text = v_flex().flex_1().min_w_0().gap(ROW_LINE_GAP).child(
        div()
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .child(label.into()),
    );

    if let Some(st) = status {
        left_text = left_text.child(st);
    }

    if let Some(det) = detail.filter(|d| !d.trim().is_empty()) {
        left_text = left_text.child(
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(det),
        );
    }

    let left = match leading {
        Some(icon) => h_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_3()
            .child(icon)
            .child(left_text)
            .into_any_element(),
        None => left_text.into_any_element(),
    };

    let mut right = h_flex().flex_shrink_0().items_center().gap_2();
    for item in trailing {
        right = right.child(item);
    }

    h_flex()
        .w_full()
        .min_h(min_height)
        .py(ROW_PADDING_Y)
        .items_center()
        .justify_between()
        .gap_4()
        .child(left)
        .child(right)
}

/// A group's last row that adds an item: a plus where row logos sit, then the label in
/// `textMuted`, brightening on hover. The caller handles the click.
pub fn settings_add_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> SmoothDiv {
    h_flex()
        .id(id)
        .w_full()
        .min_h(ROW_MIN_HEIGHT)
        .items_center()
        .gap_3()
        .cursor_pointer()
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .smooth()
        .hover_text(rush.text)
        .child(
            div()
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(KitIcon::Plus).size(crate::theme::ICON_MD)),
        )
        .child(label.into())
}

/// One line under a row's label: a 6px state dot (a ring while idle), the state in `textMuted`,
/// then an optional `textSubtle` detail that truncates rather than wrapping.
pub fn status_line(
    tone: DotTone,
    text: impl Into<SharedString>,
    detail: Option<&str>,
    mono_detail: bool,
    rush: &RushTheme,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .type_size(TYPE_MICRO)
        .child(status_dot(tone, rush))
        .child(
            div()
                .flex_shrink_0()
                .text_color(rush.text_muted)
                .child(text.into()),
        )
        .when_some(detail.filter(|d| !d.trim().is_empty()), |this, d| {
            this.child(
                div()
                    .min_w_0()
                    .pl_1p5()
                    .truncate()
                    .text_color(rush.text_subtle)
                    .when(mono_detail, |el| el.font_family(MONO_FONT_FAMILY))
                    .child(d.to_owned()),
            )
        })
        .into_any_element()
}

/// A short result under a form or list: a success line in `success`, or the shared
/// [`theme::error_line`].
pub fn inline_feedback(message: &str, is_error: bool, rush: &RushTheme) -> AnyElement {
    if is_error {
        return theme::error_line(message, rush).into_any_element();
    }
    // A long message wraps beside the icon, which stays on the first line.
    h_flex()
        .items_start()
        .gap_1p5()
        .child(
            div().h(px(16.0)).flex().items_center().child(
                Icon::new(IconName::CircleCheck)
                    .size(crate::theme::ICON_MD)
                    .text_color(rush.success),
            ),
        )
        .child(
            div()
                .min_w_0()
                .type_size(TYPE_MICRO)
                .text_color(rush.success)
                .child(message.to_owned()),
        )
        .into_any_element()
}

pub use crate::theme::segmented_control;
