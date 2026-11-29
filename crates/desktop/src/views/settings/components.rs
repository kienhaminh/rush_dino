use gpui::{
    AnyElement, App, Div, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex, v_flex,
};

use crate::fonts::MONO_FONT_FAMILY;
use crate::theme::{
    RADIUS_CONTROL_SM, RADIUS_LG, RADIUS_PILL, RADIUS_SM, RADIUS_TRACK, RushTheme, TYPE_EYEBROW,
    TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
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

pub fn page_header(
    title: impl Into<SharedString>,
    summary: impl Into<SharedString>,
    rush: &RushTheme,
) -> Div {
    v_flex()
        .gap_1p5()
        .child(
            div()
                .text_size(TYPE_TITLE)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rush.text)
                .child(title.into()),
        )
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child(summary.into()),
        )
}

/// Flat tonal `item` card (no border, no shadow) with optional external label and footnote.
pub fn settings_group(
    title: Option<&str>,
    badge: Option<AnyElement>,
    footer: Option<&str>,
    content: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    let mut outer = v_flex().w_full().gap_1p5();

    if title.is_some() || badge.is_some() {
        outer = outer.child(
            h_flex()
                .items_center()
                .gap_2()
                .min_h(px(22.0))
                .when_some(title, |this, label| {
                    this.child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_subtle)
                            .child(label.to_owned()),
                    )
                })
                .when_some(badge, |this, b| this.child(b)),
        );
    }

    let mut card = v_flex()
        .w_full()
        .px_4()
        .py_1p5()
        .rounded(RADIUS_LG)
        .bg(rush.item);
    for child in content {
        card = card.child(child);
    }
    outer = outer.child(card);

    if let Some(foot) = footer {
        outer = outer.child(
            div()
                .pt_1()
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

pub fn settings_row_with_leading(
    leading: Option<AnyElement>,
    label: impl Into<SharedString>,
    status: Option<AnyElement>,
    detail: Option<String>,
    trailing: impl IntoIterator<Item = AnyElement>,
    rush: &RushTheme,
) -> Div {
    let mut left_text = v_flex().flex_1().min_w_0().gap_1().child(
        div()
            .text_size(TYPE_SECONDARY)
            .font_weight(gpui::FontWeight::MEDIUM)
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
        .min_h(px(48.0))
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
            this.child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child("·"))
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

pub fn pill_badge(
    text: impl Into<SharedString>,
    fg: Hsla,
    bg: Hsla,
    dot_color: Option<Hsla>,
) -> AnyElement {
    h_flex()
        .items_center()
        .gap_1p5()
        .px_2()
        .h(px(22.0))
        .rounded(RADIUS_PILL)
        .bg(bg)
        .when_some(dot_color, |this, dot| {
            this.child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(dot))
        })
        .child(
            div()
                .text_size(TYPE_EYEBROW)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(fg)
                .child(text.into()),
        )
        .into_any_element()
}

pub fn neutral_chip(text: impl Into<SharedString>, mono: bool, rush: &RushTheme) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded(RADIUS_CONTROL_SM)
        .bg(rush.fill)
        .text_size(TYPE_EYEBROW)
        .text_color(rush.text_muted)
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

/// Inverse primary button (at most one per visible view per `docs/design.md` §2.3).
pub fn primary_button(id: impl Into<ElementId>, _cx: &App, _rush: &RushTheme) -> Button {
    Button::new(id)
        .primary()
        .small()
        .rounded(RADIUS_SM)
}

/// Secondary tonal button (`surface` face with `fill` hover).
pub fn soft_button(id: impl Into<ElementId>, cx: &App, rush: &RushTheme) -> Button {
    let variant = ButtonCustomVariant::new(cx)
        .color(rush.surface)
        .foreground(rush.text)
        .hover(rush.fill)
        .active(rush.selection);
    Button::new(id)
        .custom(variant)
        .small()
        .rounded(RADIUS_SM)
        .border_1()
        .border_color(rush.hair2)
}

pub fn destructive_button(id: impl Into<ElementId>, cx: &App, rush: &RushTheme) -> Button {
    let variant = ButtonCustomVariant::new(cx)
        .color(rush.danger_surface)
        .foreground(rush.danger)
        .hover(rush.danger.alpha(0.18))
        .active(rush.danger.alpha(0.24));
    Button::new(id)
        .custom(variant)
        .small()
        .rounded(RADIUS_SM)
}

pub fn segmented_control<T: Copy + PartialEq + 'static>(
    id_prefix: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    rush: &RushTheme,
    on_select: impl Fn(T, &mut gpui::Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let mut track = h_flex()
        .items_center()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(RADIUS_TRACK)
        .bg(rush.fill);

    for (idx, &(value, label)) in options.iter().enumerate() {
        let is_selected = value == selected;
        let handler = on_select.clone();
        track = track.child(
            h_flex()
                .id((id_prefix, idx))
                .items_center()
                .justify_center()
                .h(px(24.0))
                .px_2p5()
                .rounded(RADIUS_CONTROL_SM)
                .cursor_pointer()
                .text_size(TYPE_MICRO)
                .font_weight(if is_selected {
                    gpui::FontWeight::MEDIUM
                } else {
                    gpui::FontWeight::NORMAL
                })
                .when(is_selected, |this| {
                    this.bg(rush.surface)
                        .text_color(rush.text)
                        .border_1()
                        .border_color(rush.hair)
                })
                .when(!is_selected, |this| {
                    this.text_color(rush.text_muted)
                        .hover(|s| s.text_color(rush.text).bg(rush.hover))
                })
                .on_click(move |_, window, cx| {
                    handler(value, window, cx);
                })
                .child(label),
        );
    }

    track.into_any_element()
}
