//! Small pieces the Brain tabs share: list rows and groups, headings, key/value rows, stat
//! tiles, the item quote, the inspector frame, its trail and avatar stack, and states.

use gpui::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable as _, h_flex, scroll::ScrollableElement as _, spinner::Spinner, v_flex,
};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::AgentSummary;
use crate::models::brain::{TextSpan, quote_words};
use crate::shell::WINDOW_HEADER_HEIGHT;
use crate::theme::{
    RADIUS_CONTROL_SM, RADIUS_MD, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY, icon_button, secondary_button,
};
use crate::views::chat::avatar::{STACK_OVERLAP_SHARE, render_stacked_bot_avatar};

use super::{BrainView, INSPECTOR_WIDTH, Selected};

/// Horizontal padding of the list column: its header row, groups and rows start here.
pub(super) const LIST_PAD_X: f32 = 24.0;
/// A row's inner padding, so its text sits 10px in (mock `.br-m`); rows keep a 1px clear border
/// for the focus ring, which takes the other pixel.
const ROW_PAD_X: f32 = 9.0;
const ROW_PAD_Y: f32 = 7.0;
/// The trail's icon column (mock `.br-ev`).
const TRAIL_ICON: f32 = 20.0;
/// Avatars a stack shows before it counts the rest.
const STACK_MAX: usize = 6;

/// A group or section heading: Secondary weight 500 in `textSubtle`, with an optional count.
fn heading(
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
                    .font_weight(FontWeight::NORMAL)
                    .text_size(TYPE_MICRO)
                    .child(count.to_string()),
            )
        })
}

/// A titled group of list rows; the heading lines up with the rows' text.
pub(super) fn group(
    title: impl Into<SharedString>,
    count: Option<usize>,
    rows: impl IntoIterator<Item = AnyElement>,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .child(
            div()
                .px(px(ROW_PAD_X + 1.0))
                .pb_1()
                .child(heading(title, count, rush)),
        )
        .children(rows)
        .into_any_element()
}

/// A list row (mock `.br-m`): a title over a meta line, on `selection` while its item is in
/// the inspector and `fill` on hover. Tab reaches it; choosing it again closes the inspector.
pub(super) fn list_row(
    id: impl Into<SharedString>,
    item: Selected,
    selected: bool,
    rush: RushTheme,
    cx: &mut gpui::Context<BrainView>,
) -> gpui::Stateful<gpui::Div> {
    let row = v_flex()
        .id(id.into())
        .w_full()
        .gap(px(2.0))
        .px(px(ROW_PAD_X))
        .py(px(ROW_PAD_Y))
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .map(|this| {
            if selected {
                this.bg(rush.selection)
            } else {
                this.hover(|s| s.bg(rush.fill))
            }
        })
        .active(|s| s.bg(rush.selection));
    activatable(row, rush, cx, move |this, window, cx| {
        let toggled = (this.selected.as_ref() != Some(&item)).then(|| item.clone());
        this.select(toggled, window, cx);
    })
}

/// A row's one-line title: one step above its meta line.
pub(super) fn row_title(text: impl Into<SharedString>, rush: RushTheme) -> gpui::Div {
    div()
        .truncate()
        .text_size(TYPE_SECONDARY)
        .line_height(px(20.0))
        .text_color(rush.text)
        .child(text.into())
}

/// A row's one-line meta text in `color`.
pub(super) fn row_meta(text: impl Into<SharedString>, color: Hsla) -> gpui::Div {
    div()
        .truncate()
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(color)
        .child(text.into())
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

/// A mono value: ids, paths, timestamps.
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
        .gap_2()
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
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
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
    notice(
        "Knowledge is not built yet",
        "Files and folders you add here will be indexed for the bots to look up. \
         The server cannot store them yet.",
        None,
        rush,
    )
}

/// The inspector frame: a header row with its quiet title and Close, then a scrolling body.
/// Docked it is a column split off by `hair`; floating it is a `raised` layer with
/// `shadowFloat`.
pub(super) fn inspector(
    id: &'static str,
    title: String,
    body: Vec<AnyElement>,
    floating: bool,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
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
            h_flex()
                .h(WINDOW_HEADER_HEIGHT)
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
                        .pt_2()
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

/// The text an inspector leads with (mock `.br-quote`). Code the bots wrote between backticks
/// shows as inline code, as in chat: mono on `fill`, kept with the punctuation touching it;
/// code longer than the panel wraps inside its chip.
pub(super) fn quote(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    let text = text.into();
    let base = || {
        div()
            .w_full()
            .text_size(TYPE_HEADLINE)
            .line_height(px(24.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rush.text)
    };
    if !text.contains('`') {
        return base().child(text).into_any_element();
    }
    let words = quote_words(&text);
    if !words.iter().flatten().any(|span| span.code) {
        return base().child(text).into_any_element();
    }
    // Words wrap as units; the gap stands in for the space between them.
    base()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(4.0))
        .children(words.into_iter().map(|word| {
            h_flex()
                .min_w_0()
                .max_w_full()
                .items_center()
                .children(word.into_iter().map(|span| quote_span(span, rush)))
        }))
        .into_any_element()
}

fn quote_span(span: TextSpan, rush: RushTheme) -> AnyElement {
    if !span.code {
        return div().child(span.text).into_any_element();
    }
    div()
        .min_w_0()
        .px_1()
        .py(px(1.0))
        .rounded(RADIUS_CONTROL_SM)
        .bg(rush.fill)
        .font_family(MONO_FONT_FAMILY)
        .text_size(TYPE_SECONDARY)
        .line_height(px(18.0))
        .child(span.text)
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

/// One step of an inspector trail (mock `.br-ev`): an icon or avatar on a connector line, the
/// step's line with its time and control, and its detail lines below.
pub(super) struct TrailStep {
    pub icon: AnyElement,
    pub line: AnyElement,
    pub time: Option<String>,
    pub control: Option<AnyElement>,
    pub details: Vec<AnyElement>,
}

/// Steps joined by a `hair` line through their icons, oldest first.
pub(super) fn trail(steps: Vec<TrailStep>, rush: RushTheme) -> Vec<AnyElement> {
    let last = steps.len().saturating_sub(1);
    steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| {
            let connector = |show: bool| {
                div()
                    .w(px(1.0))
                    .when(show, |this| this.bg(rush.hair2))
            };
            h_flex()
                .w_full()
                .items_stretch()
                .gap_2()
                .child(
                    v_flex()
                        .w(px(TRAIL_ICON))
                        .flex_shrink_0()
                        .items_center()
                        .child(connector(index > 0).h(px(2.0)))
                        .child(
                            h_flex()
                                .size(px(24.0))
                                .items_center()
                                .justify_center()
                                .child(step.icon),
                        )
                        .child(connector(index < last).flex_1()),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .pt(px(2.0))
                        .pb_2()
                        .gap(px(2.0))
                        .child(
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .py(px(3.0))
                                        .text_size(TYPE_SECONDARY)
                                        .line_height(px(18.0))
                                        .text_color(rush.text_muted)
                                        .child(step.line),
                                )
                                .when_some(step.time, |this, time| {
                                    this.child(
                                        h_flex()
                                            .h(px(24.0))
                                            .flex_shrink_0()
                                            .items_center()
                                            .child(mono(time).text_color(rush.text_subtle)),
                                    )
                                })
                                .children(step.control),
                        )
                        .children(step.details),
                )
                .into_any_element()
        })
        .collect()
}

/// A trail step's plain icon (no box), in `icon`.
pub(super) fn trail_icon(icon: Icon, rush: RushTheme) -> AnyElement {
    icon.size(px(14.0)).text_color(rush.icon).into_any_element()
}

/// A trail step's detail line: a reason, earlier text or error.
pub(super) fn trail_detail(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(color)
        .child(text.into())
        .into_any_element()
}

/// Overlapping bot avatars, each cutting a gap shaped like itself, in `face` (the panel
/// behind them), into the one before; past [`STACK_MAX`] the rest are counted.
pub(super) fn avatar_stack(
    ids: &[String],
    agents: &[AgentSummary],
    face: Hsla,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    const STACK_AVATAR: f32 = 18.0;
    let shown = ids.len().min(STACK_MAX);
    h_flex()
        .flex_shrink_0()
        .items_center()
        .children(ids[..shown].iter().enumerate().map(|(index, id)| {
            div()
                .flex()
                .when(index > 0, |this| this.ml(px(-STACK_AVATAR * STACK_OVERLAP_SHARE)))
                .child(render_stacked_bot_avatar(
                    agents.iter().find(|a| &a.id == id),
                    id,
                    STACK_AVATAR,
                    face,
                    cx,
                ))
        }))
        .when(ids.len() > shown, |this| {
            this.child(
                div()
                    .pl_1()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(format!("+{}", ids.len() - shown)),
            )
        })
        .into_any_element()
}

/// Makes a list row keyboard-reachable: a Tab stop with an `accent` ring when focused from the
/// keyboard. GPUI turns Enter and Space on a focused element into its click. Rows keep a clear
/// 1px border so the ring does not move them; take 1px off their padding.
pub(super) fn activatable(
    row: gpui::Stateful<gpui::Div>,
    rush: RushTheme,
    cx: &mut gpui::Context<BrainView>,
    action: impl Fn(&mut BrainView, &mut Window, &mut gpui::Context<BrainView>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    row.tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rush.accent))
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
}
