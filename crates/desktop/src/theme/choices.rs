//! The one card for whatever waits on the person in a chat: a question, a few choices, and the
//! chat box as the way to say anything else. A bot's question, an approval, a paused routine, a
//! connector's question and a request for this computer all use it, so the person meets one
//! shape and never fills in a form.

use gpui::{
    Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    Stateful, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, h_flex, v_flex};

use super::{
    ICON_MD, ICON_SM, LIST_ROW_HEIGHT, RADIUS_LG, RADIUS_MD, RADIUS_SM, RushTheme, SmoothDiv,
    SmoothHoverExt as _, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, TagTone, TypeScale as _, tag,
};

/// The widest a choice card grows in a transcript.
pub const CHOICE_CARD_MAX_WIDTH: Pixels = px(560.0);

/// Where the text of a choice card's question, rows and footer starts inside its frame.
pub const CHOICE_INSET: Pixels = px(10.0);

/// A choice card's frame: one bordered unit on the page's own surface, holding the question
/// ([`choice_question`]), its rows ([`choice_row`]) and the footer ([`choice_footer`]).
pub fn choice_card(id: impl Into<ElementId>, rush: &RushTheme) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w_full()
        .max_w(CHOICE_CARD_MAX_WIDTH)
        .p(px(4.0))
        .rounded(RADIUS_LG)
        .border_1()
        .border_color(rush.border)
}

/// The question at the top of a choice card: one line of what is asked, with its context
/// under it when there is any.
pub fn choice_question(
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    rush: &RushTheme,
) -> Div {
    v_flex()
        .w_full()
        .px(CHOICE_INSET)
        .pt(px(8.0))
        .pb(px(6.0))
        .gap_0p5()
        .child(
            div()
                .prose_size(TYPE_BODY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(title.into()),
        )
        .when_some(detail, |col, detail| {
            col.child(
                div()
                    .prose_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(detail),
            )
        })
}

/// How a [`choice_row`] answers when clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoicePick {
    /// Picking it is the answer: the row sends at once (a chevron says so).
    Answer,
    /// One of several the person ticks before sending: a tick box shows whether it is ticked.
    Tick(bool),
}

/// One choice on a choice card: its label, a line under it when the asker gave one, and
/// "Recommended" on the choice the asker suggests. Fills only on hover and while ticked; the
/// caller adds the click.
pub fn choice_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    recommended: bool,
    pick: ChoicePick,
    rush: &RushTheme,
) -> SmoothDiv {
    let ticked = pick == ChoicePick::Tick(true);
    h_flex()
        .id(id)
        .w_full()
        .min_h(LIST_ROW_HEIGHT)
        .px(CHOICE_INSET)
        .py(px(6.0))
        .gap(px(10.0))
        .items_center()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .when(ticked, |row| row.bg(rush.selection))
        .when_some(
            match pick {
                ChoicePick::Tick(ticked) => Some(choice_tick(ticked, rush)),
                ChoicePick::Answer => None,
            },
            |row, tick| row.child(tick),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .type_size(TYPE_BODY)
                        .text_color(rush.text)
                        .child(label.into()),
                )
                .when_some(description, |col, description| {
                    col.child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(description),
                    )
                }),
        )
        .when(recommended, |row| {
            row.child(tag("Recommended", TagTone::Accent, rush))
        })
        .when(pick == ChoicePick::Answer, |row| {
            row.child(
                Icon::new(IconName::ChevronRight)
                    .size(ICON_MD)
                    .flex_shrink_0()
                    .text_color(rush.icon),
            )
        })
        .smooth()
        .transition_bg()
        .hover_bg(rush.fill)
        .active_bg(rush.selection)
}

/// The tick box of a [`ChoicePick::Tick`] row: 16px, `RADIUS_SM`, filled with the accent and a
/// check once ticked.
pub fn choice_tick(ticked: bool, rush: &RushTheme) -> gpui::AnyElement {
    div()
        .size(px(16.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_SM)
        .border_1()
        .border_color(if ticked {
            rush.accent
        } else {
            rush.border_strong
        })
        .when(ticked, |tick| {
            tick.bg(rush.accent).child(
                Icon::new(IconName::Check)
                    .size(ICON_SM)
                    .text_color(rush.on_accent),
            )
        })
        .into_any_element()
}

/// The note at the foot of a choice card ("Or reply in chat"), with the card's own buttons on
/// the right: Skip, or Send for ticked choices.
pub fn choice_footer(
    note: impl Into<SharedString>,
    actions: impl IntoIterator<Item = gpui::AnyElement>,
    rush: &RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .min_h(px(36.0))
        .pl(CHOICE_INSET)
        .pr(px(4.0))
        .pt_1()
        .gap_2()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(note.into()),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_2()
                .items_center()
                .children(actions),
        )
}

/// A quiet line inside a choice card for a step under way ("Working…") in place of its rows.
pub fn choice_status(text: impl Into<SharedString>, rush: &RushTheme) -> Div {
    div()
        .w_full()
        .px(CHOICE_INSET)
        .py(px(6.0))
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .child(text.into())
}
