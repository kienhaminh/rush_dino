//! Small pieces the Brain tabs share: headings, key/value rows, stat tiles, states and the
//! inspector frame.

use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable as _, h_flex, scroll::ScrollableElement as _, spinner::Spinner, v_flex,
};

use crate::fonts::MONO_FONT_FAMILY;
use crate::shell::{PAGE_HEADER_HEIGHT, window_drag};
use crate::theme::{
    RADIUS_MD, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, icon_button,
    secondary_button,
};

use super::INSPECTOR_WIDTH;

/// Horizontal padding of the list column.
pub(super) const LIST_PAD_X: f32 = 24.0;

/// A group or section heading: Secondary weight 500 in `textSubtle`, with an optional count.
pub(super) fn heading(
    title: impl Into<SharedString>,
    count: Option<usize>,
    rush: RushTheme,
) -> gpui::Div {
    h_flex()
        .h(px(20.0))
        .gap_2()
        .items_center()
        .text_size(TYPE_SECONDARY)
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text_subtle)
        .child(title.into())
        .when_some(count, |this, count| {
            this.child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .font_weight(FontWeight::NORMAL)
                    .text_size(TYPE_MICRO)
                    .child(count.to_string()),
            )
        })
}

/// A label on the left, its value on the right (mock `.br-kv`).
pub(super) fn kv_row(label: &'static str, value: impl IntoElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .min_h(px(28.0))
        .gap_3()
        .items_center()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .child(div().flex_shrink_0().child(label))
        .child(
            div()
                .ml_auto()
                .min_w_0()
                .text_right()
                .text_color(rush.text)
                .child(value),
        )
        .into_any_element()
}

/// A mono value: ids, paths, numbers.
pub(super) fn mono(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .font_family(MONO_FONT_FAMILY)
        .text_size(TYPE_MICRO)
        .child(text.into())
}

/// Three stat tiles on `item` (mock `.br-stats`).
pub(super) fn stats(tiles: [(&'static str, String); 3], rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .gap(px(6.0))
        .children(tiles.into_iter().map(|(label, value)| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .px(px(10.0))
                .py_2()
                .rounded(RADIUS_MD)
                .bg(rush.item)
                .child(
                    // Labels stay on one line so the three tiles keep one height.
                    div()
                        .truncate()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child(label),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(value),
                )
        }))
        .into_any_element()
}

/// An inspector section: a heading over its rows.
pub(super) fn section(title: &'static str, rows: Vec<AnyElement>, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(heading(title, None, rush))
        .child(v_flex().w_full().children(rows))
        .into_any_element()
}

/// The list column's loading line.
pub(super) fn loading(label: &'static str, rush: RushTheme) -> AnyElement {
    h_flex()
        .px(px(LIST_PAD_X))
        .pt_2()
        .gap_2()
        .items_center()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .child(Spinner::new().small().color(rush.text_muted))
        .child(label)
        .into_any_element()
}

/// A centred message, with an optional action.
pub(super) fn notice(
    title: &'static str,
    detail: impl Into<SharedString>,
    action: Option<AnyElement>,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .px(px(LIST_PAD_X))
        .child(
            div()
                .text_size(TYPE_HEADLINE)
                .line_height(px(22.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(title),
        )
        .child(
            div()
                .max_w(px(420.0))
                .text_center()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text_muted)
                .child(detail.into()),
        )
        .children(action.map(|action| div().pt_2().child(action)))
        .into_any_element()
}

/// A source that failed to load, with a retry.
pub(super) fn load_error(
    id: &'static str,
    title: &'static str,
    detail: String,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    rush: RushTheme,
) -> AnyElement {
    notice(
        title,
        detail,
        Some(
            secondary_button(id)
                .label("Try again")
                .on_click(on_retry)
                .into_any_element(),
        ),
        rush,
    )
}

/// A one-line note in the list column, such as a secondary source that failed.
pub(super) fn inline_note(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .px(px(LIST_PAD_X))
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(rush.danger)
        .child(text.into())
        .into_any_element()
}

/// Knowledge has no server routes yet; the tab says so and offers nothing to click.
pub(super) fn knowledge_empty(rush: RushTheme) -> AnyElement {
    v_flex()
        .size_full()
        .child(
            window_drag(div().id("brain-knowledge-header"))
                .h(PAGE_HEADER_HEIGHT)
                .flex_shrink_0(),
        )
        .child(div().flex_1().min_h_0().child(notice(
            "Knowledge is not built yet",
            "Files and folders you add here will be indexed for the bots to look up. \
             The server cannot store them yet.",
            None,
            rush,
        )))
        .into_any_element()
}

/// The inspector frame: a header row with its title and Close, then a scrolling body. Docked it
/// is a column split off by `hair`; floating it is a `raised` layer with `shadowFloat`.
pub(super) fn inspector(
    id: &'static str,
    title: String,
    body: Vec<AnyElement>,
    floating: bool,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    rush: RushTheme,
    shadow: Vec<gpui::BoxShadow>,
) -> AnyElement {
    let panel = v_flex()
        .id(id)
        .w(px(INSPECTOR_WIDTH))
        .h_full()
        .flex_shrink_0()
        .map(|this| {
            if floating {
                this.bg(rush.raised).shadow(shadow)
            } else {
                this.bg(rush.canvas).border_l_1().border_color(rush.hair)
            }
        })
        .child(
            window_drag(h_flex().id("brain-inspector-header"))
                .h(PAGE_HEADER_HEIGHT)
                .flex_shrink_0()
                .pl_5()
                .pr_3()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_subtle)
                        .child(title),
                )
                .child(
                    icon_button("brain-inspector-close")
                        .tooltip("Close")
                        .on_click(on_close)
                        .child(Icon::new(IconName::Close).size(px(14.0))),
                ),
        )
        .child(
            div()
                .id("brain-inspector-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(20.0))
                        .px_5()
                        .pt_1()
                        .pb_5()
                        .children(body),
                ),
        );
    if floating {
        div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .child(panel)
            .into_any_element()
    } else {
        panel.into_any_element()
    }
}

/// The text an inspector leads with (mock `.br-quote`).
pub(super) fn quote(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .text_size(TYPE_HEADLINE)
        .line_height(px(24.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text)
        .child(text.into())
        .into_any_element()
}

/// Body text in the inspector.
pub(super) fn body_text(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .text_size(TYPE_BODY)
        .line_height(px(21.0))
        .text_color(rush.text_muted)
        .child(text.into())
        .into_any_element()
}

/// Makes a list row keyboard-reachable: a Tab stop with an `accent` ring when focused from the
/// keyboard. GPUI turns Enter and Space on a focused element into its click. Rows keep a clear
/// 1px border so the ring does not move them; take 1px off their padding.
pub(super) fn activatable(
    row: gpui::Stateful<gpui::Div>,
    rush: RushTheme,
    cx: &mut gpui::Context<super::BrainView>,
    action: impl Fn(&mut super::BrainView, &mut Window, &mut gpui::Context<super::BrainView>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    use gpui::StatefulInteractiveElement as _;
    row.tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rush.accent))
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
}
