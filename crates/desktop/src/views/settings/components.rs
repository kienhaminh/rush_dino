use gpui::{
    AnyElement, App, Div, ElementId, Hsla, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, Sizable, button::Button, h_flex, v_flex};

use crate::fonts::MONO_FONT_FAMILY;
use crate::theme::{
    self, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, grouped_list,
    section_label,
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

pub fn page_header(title: impl Into<SharedString>, rush: &RushTheme) -> Div {
    div()
        .text_size(TYPE_TITLE)
        .line_height(px(26.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rush.text)
        .child(title.into())
}

/// Grouped settings list: optional section label (`textSubtle` 13px) with an optional trailing
/// element, rows on `item` fill separated by `hair` dividers, and an optional footnote. A
/// press in it never drags the window, since the page scrolls it into the top strip.
pub fn settings_group(
    title: Option<&str>,
    badge: Option<AnyElement>,
    footer: Option<&str>,
    content: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    let mut outer = crate::shell::stops_window_drag(v_flex()).w_full().gap_1p5();

    if title.is_some() || badge.is_some() {
        outer = outer.child(
            h_flex()
                .items_center()
                .gap_2()
                .px(px(2.0))
                .when_some(title, |this, label| {
                    this.child(section_label(label.to_owned(), rush))
                })
                .when_some(badge, |this, b| this.child(b)),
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
                .text_color(rush.text_subtle)
                .child(foot.to_owned()),
        );
    }

    outer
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

/// Settings row (min 52px): label 13px `text`, optional status line and 12px `textSubtle` detail,
/// trailing controls on the right. Horizontal padding comes from [`settings_group`].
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
        .min_h(px(52.0))
        .py_2p5()
        .items_center()
        .justify_between()
        .gap_4()
        .child(left)
        .child(right)
}

pub fn status_line(
    tone: DotTone,
    text: impl Into<SharedString>,
    detail: Option<&str>,
    mono_detail: bool,
    rush: &RushTheme,
) -> AnyElement {
    let dot_el = if matches!(tone, DotTone::Idle) {
        div()
            .size(px(7.0))
            .rounded(RADIUS_PILL)
            .border_1()
            .border_color(rush.text_subtle)
    } else {
        div()
            .size(px(7.0))
            .rounded(RADIUS_PILL)
            .bg(tone.color(rush))
    };

    h_flex()
        .items_center()
        .gap_1p5()
        .flex_wrap()
        .child(dot_el)
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(text.into()),
        )
        .when_some(detail.filter(|d| !d.trim().is_empty()), |this, d| {
            this.child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child("·"),
            )
            .child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .when(mono_detail, |el| el.font_family(MONO_FONT_FAMILY))
                    .child(d.to_owned()),
            )
        })
        .into_any_element()
}

/// Status text in `fg` with an optional leading dot. Kept for callers; it no longer draws a pill
/// face (DESIGN_RULES: no decorative pills or badges), so `_bg` is ignored.
pub fn pill_badge(
    text: impl Into<SharedString>,
    fg: Hsla,
    _bg: Hsla,
    dot_color: Option<Hsla>,
) -> AnyElement {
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
    pill_badge(
        "Using credits",
        rush.attention,
        rush.attention_surface,
        Some(rush.attention_fill),
    )
}

pub fn inline_feedback(message: &str, is_error: bool, rush: &RushTheme) -> AnyElement {
    let fg = if is_error { rush.danger } else { rush.success };
    let icon = if is_error {
        IconName::CircleAlert
    } else {
        IconName::CircleCheck
    };
    h_flex()
        .items_center()
        .gap_1p5()
        .child(Icon::new(icon).small().text_color(fg))
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(fg)
                .child(message.to_owned()),
        )
        .into_any_element()
}

/// Inverse Primary button (at most one per visible view). See [`crate::theme::primary_button`].
pub fn primary_button(id: impl Into<ElementId>, _cx: &App, _rush: &RushTheme) -> Button {
    theme::primary_button(id)
}

/// Secondary button. See [`crate::theme::secondary_button`].
pub fn soft_button(id: impl Into<ElementId>, _cx: &App, _rush: &RushTheme) -> Button {
    theme::secondary_button(id)
}

/// Destructive button. See [`crate::theme::destructive_button`].
pub fn destructive_button(id: impl Into<ElementId>, _cx: &App, _rush: &RushTheme) -> Button {
    theme::destructive_button(id)
}

pub use crate::theme::segmented_control;
