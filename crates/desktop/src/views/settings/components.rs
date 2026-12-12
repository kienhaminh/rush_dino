use gpui::{
    AnyElement, App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Stateful, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, Sizable, button::Button, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::theme::{
    self, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, grouped_list, section_label,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotTone {
    Ok,
    Idle,
    Live,
    Bad,
}

impl DotTone {
    pub fn color(self, rush: &RushTheme) -> Hsla {
        match self {
            Self::Ok => rush.success_fill,
            Self::Idle => rush.icon,
            Self::Live => rush.accent,
            Self::Bad => rush.danger,
        }
    }
}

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

/// Grouped settings list: optional section label (`textSubtle` 13px) with an optional trailing
/// element, rows on `item` fill separated by `hair` dividers, and an optional footnote.
pub fn settings_group(
    title: Option<&str>,
    trailing: Option<AnyElement>,
    footer: Option<&str>,
    content: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    let mut outer = v_flex().w_full().gap_2();

    if title.is_some() || trailing.is_some() {
        outer = outer.child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px(px(2.0))
                .when_some(title, |this, label| {
                    this.child(section_label(label.to_owned(), rush))
                })
                .when_some(trailing, |this, b| this.child(b)),
        );
    }

    let rows = content
        .into_iter()
        .map(|row| div().w_full().px_4().child(row).into_any_element());
    outer = outer.child(grouped_list(rows, rush));

    if let Some(foot) = footer {
        outer = outer.child(
            div()
                .px(px(2.0))
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.text_subtle)
                .child(foot.to_owned()),
        );
    }

    outer
}

/// Shortest settings row: one line of text beside a 24px control.
pub const ROW_MIN_HEIGHT: gpui::Pixels = px(44.0);

pub fn settings_row(
    label: impl Into<SharedString>,
    status: Option<AnyElement>,
    detail: Option<String>,
    trailing: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    settings_row_with_leading(None, label, status, detail, trailing, rush)
}

/// Settings row (min 44px): label 13px `text`, then at most a one-line status (dot, state and
/// detail, see [`status_line`]) and a 12px `textSubtle` detail that may wrap, trailing controls on
/// the right. Horizontal padding comes from [`settings_group`].
pub fn settings_row_with_leading(
    leading: Option<AnyElement>,
    label: impl Into<SharedString>,
    status: Option<AnyElement>,
    detail: Option<String>,
    trailing: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    let mut left_text = v_flex().flex_1().min_w_0().gap_0p5().child(
        div()
            .text_size(TYPE_SECONDARY)
            .line_height(px(18.0))
            .text_color(rush.text)
            .child(label.into()),
    );

    if let Some(st) = status {
        left_text = left_text.child(st);
    }

    if let Some(det) = detail.filter(|d| !d.trim().is_empty()) {
        left_text = left_text.child(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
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
        .min_h(ROW_MIN_HEIGHT)
        .py_2p5()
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
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .min_h(ROW_MIN_HEIGHT)
        .items_center()
        .gap_3()
        .cursor_pointer()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .hover(|s| s.text_color(rush.text))
        .child(
            div()
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(KitIcon::Plus).size(px(14.0))),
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
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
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
                    .flex_shrink_0()
                    .text_color(rush.text_subtle)
                    .child("·"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rush.text_subtle)
                    .when(mono_detail, |el| el.font_family(MONO_FONT_FAMILY))
                    .child(d.to_owned()),
            )
        })
        .into_any_element()
}

/// A state as a 6px dot: filled, or a ring while idle.
pub fn status_dot(tone: DotTone, rush: &RushTheme) -> AnyElement {
    let dot = div().size(px(6.0)).flex_shrink_0().rounded(RADIUS_PILL);
    if tone == DotTone::Idle {
        dot.border_1().border_color(rush.text_subtle)
    } else {
        dot.bg(tone.color(rush))
    }
    .into_any_element()
}

/// Status text in `fg` with an optional leading dot.
pub fn pill_badge(text: impl Into<SharedString>, fg: Hsla, dot_color: Option<Hsla>) -> AnyElement {
    h_flex()
        .items_center()
        .gap_1p5()
        .when_some(dot_color, |this, dot| {
            this.child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(dot))
        })
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(fg)
                .child(text.into()),
        )
        .into_any_element()
}

/// Plain `textSubtle` meta text (12px; mono for machine-authored values). No chip face.
pub fn neutral_chip(text: impl Into<SharedString>, mono: bool, rush: &RushTheme) -> AnyElement {
    div()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .when(mono, |this| this.font_family(MONO_FONT_FAMILY))
        .child(text.into())
        .into_any_element()
}

pub fn using_credits_pill(rush: &RushTheme) -> AnyElement {
    pill_badge("Using credits", rush.attention, Some(rush.attention_fill))
}

pub fn inline_feedback(message: &str, is_error: bool, rush: &RushTheme) -> AnyElement {
    let fg = if is_error { rush.danger } else { rush.success };
    let icon = if is_error {
        IconName::CircleAlert
    } else {
        IconName::CircleCheck
    };
    // A long message wraps beside the icon, which stays on the first line.
    h_flex()
        .items_start()
        .gap_1p5()
        .child(
            div()
                .h(px(16.0))
                .flex()
                .items_center()
                .child(Icon::new(icon).small().text_color(fg)),
        )
        .child(
            div()
                .min_w_0()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(fg)
                .child(message.to_owned()),
        )
        .into_any_element()
}

/// Secondary button. See [`crate::theme::secondary_button`].
pub fn soft_button(id: impl Into<ElementId>, _cx: &App, _rush: &RushTheme) -> Button {
    theme::secondary_button(id)
}

pub use crate::theme::segmented_control;
