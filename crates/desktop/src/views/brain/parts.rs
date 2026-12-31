//! Small pieces the Brain tabs share, so Memory, History and Skills read as one page: the reading
//! column, a group of rows on its sheet, the row itself, key/value rows, the item quote, the
//! inspector frame, its trail and avatar stack, and states.

use gpui::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex, scroll::ScrollableElement as _, v_flex};

use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::AgentSummary;
use crate::models::brain::{TextSpan, quote_words};
use crate::shell::WINDOW_HEADER_HEIGHT;
use crate::theme::{
    self, KeyboardStop as _, RADIUS_SM, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY,
};
use crate::views::chat::avatar::{STACK_OVERLAP_SHARE, render_stacked_bot_avatar};

use super::{BrainView, INSPECTOR_WIDTH, Selected};
use crate::theme::TypeScale as _;

/// How far a row's fill reaches past its text on each side, its 1px focus edge included.
const ROW_REACH: f32 = 9.0;
/// The tabs' reading column.
const COLUMN_MAX_WIDTH: f32 = 960.0;
/// The leading mark of a group's heading and of a row: an avatar or an icon.
pub(super) const MARK: f32 = 20.0;
/// Avatars a stack shows before it counts the rest.
const STACK_MAX: usize = 6;

/// What a list row says: the item's text, one quiet sentence under it, and at its end the tags
/// and the time that set it apart.
pub(super) struct Row {
    /// Who did it, where that leads (History).
    pub mark: Option<AnyElement>,
    pub title: SharedString,
    pub meta: SharedString,
    pub tags: Vec<AnyElement>,
    /// A short fact in figures or a few words, such as the day.
    pub side: Option<SharedString>,
    pub control: Option<AnyElement>,
    pub error: Option<String>,
}

impl Row {
    pub fn new(title: impl Into<SharedString>, meta: impl Into<SharedString>) -> Self {
        Self {
            mark: None,
            title: title.into(),
            meta: meta.into(),
            tags: Vec::new(),
            side: None,
            control: None,
            error: None,
        }
    }

    /// The row's content. The title takes two lines before it is cut; what stands at the end
    /// is centred on the title's first line.
    pub fn content(self, rush: RushTheme) -> gpui::Div {
        let line = theme::line_height(TYPE_BODY);
        let ends = !self.tags.is_empty() || self.side.is_some() || self.control.is_some();
        h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .items_start()
            .children(self.mark.map(|mark| {
                h_flex()
                    .w(px(MARK))
                    .h(line)
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .child(mark)
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .type_size(TYPE_BODY)
                            .text_color(rush.text)
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(self.title),
                    )
                    .when(!self.meta.is_empty(), |column| {
                        column.child(
                            div()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(self.meta),
                        )
                    })
                    .children(self.error.map(|error| trail_detail(error, rush.danger))),
            )
            .when(ends, |row| {
                row.child(
                    h_flex()
                        .h(line)
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .children(self.tags)
                        .children(
                            self.side
                                .map(|side| time(side).text_color(rush.text_subtle)),
                        )
                        .children(self.control),
                )
            })
    }
}

/// A named group of rows on one sheet, as Plugins and Settings have theirs: `mark` says what
/// kind of thing the group belongs to, `count` how many it holds.
pub(super) fn group(
    mark: Option<AnyElement>,
    title: impl Into<SharedString>,
    count: Option<usize>,
    rows: Vec<AnyElement>,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .px(theme::GROUP_INSET)
                .min_h(px(MARK))
                .gap_2()
                .items_center()
                .children(mark)
                .child(theme::detail_heading(title, &rush).min_w_0().truncate())
                .children(count.map(|count| time(count.to_string()).text_color(rush.text_subtle))),
        )
        .child(theme::grouped_rows(rows, &rush))
        .into_any_element()
}

/// A tab's scrolling page: its groups in one reading column, centred while there is room.
pub(super) fn page(id: &'static str, groups: Vec<AnyElement>, padding: gpui::Pixels) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .overflow_y_scrollbar()
        .child(
            v_flex().w_full().items_center().child(
                v_flex()
                    .w_full()
                    .max_w(px(COLUMN_MAX_WIDTH) + padding * 2.0)
                    .gap_6()
                    .p(padding)
                    .children(groups),
            ),
        )
        .into_any_element()
}

/// A row that opens its item beside the list; choosing it again closes the inspector. Tab
/// reaches it. Its fill stands clear of the sheet's hairlines and reaches past its text.
pub(super) fn list_row(
    id: impl Into<SharedString>,
    item: Selected,
    selected: bool,
    content: Row,
    rush: RushTheme,
    cx: &mut gpui::Context<BrainView>,
) -> AnyElement {
    let row = row_frame(id).child(content.content(rush));
    let row = activatable(
        theme::pick_row(row, selected, &rush),
        rush,
        cx,
        move |this, window, cx| {
            let toggled = (this.selected.as_ref() != Some(&item)).then(|| item.clone());
            this.select(toggled, window, cx);
        },
    );
    row_place(row)
}

/// A row with nothing to open, on the same lines as [`list_row`].
pub(super) fn plain_row(id: impl Into<SharedString>, content: impl IntoElement) -> AnyElement {
    row_place(
        row_frame(id)
            .border_1()
            .border_color(gpui::transparent_black())
            .child(content),
    )
}

fn row_frame(id: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div().id(id.into()).w_full().px(px(ROW_REACH - 1.0)).py_2()
}

fn row_place(row: impl IntoElement) -> AnyElement {
    v_flex()
        .mx(px(-ROW_REACH))
        .py_1()
        .child(row)
        .into_any_element()
}

/// The icon that heads a group, as wide as an avatar would be.
pub(super) fn group_icon(icon: KitIcon, rush: RushTheme) -> AnyElement {
    h_flex()
        .size(px(MARK))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size(theme::ICON_LG).text_color(rush.icon))
        .into_any_element()
}

/// A label on the left, its value on the right (mock `.br-kv`).
pub(super) fn kv_row(label: &'static str, value: impl IntoElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .min_h(px(36.0))
        .py_1p5()
        .gap_3()
        .items_center()
        .type_size(TYPE_SECONDARY)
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

/// When something happened, in figures that keep their column.
pub(super) fn time(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .type_size(TYPE_MICRO)
        .tabular_nums()
        .child(text.into())
}

/// A mono value: ids and paths.
pub(super) fn mono(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .font_family(MONO_FONT_FAMILY)
        .type_size(TYPE_MICRO)
        .child(text.into())
}

/// An inspector section: a heading over its rows.
pub(super) fn section(title: &'static str, rows: Vec<AnyElement>, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(theme::detail_heading(title, &rush))
        .child(v_flex().w_full().children(rows))
        .into_any_element()
}

/// The inspector's facts on one sheet, a hairline between them.
pub(super) fn facts(title: &'static str, rows: Vec<AnyElement>, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(theme::detail_heading(title, &rush))
        .child(theme::grouped_rows(rows, &rush))
        .into_any_element()
}

/// A tab before its first answer: one group whose rows stand where the real ones will.
pub(super) fn loading(padding: gpui::Pixels, rush: RushTheme, cx: &App) -> AnyElement {
    let rows = (0..6)
        .map(|n: usize| {
            plain_row(
                format!("brain-loading-{n}"),
                theme::skeleton_row(
                    "brain-skeleton",
                    n,
                    None,
                    TYPE_BODY,
                    Some(TYPE_MICRO),
                    &rush,
                    cx,
                ),
            )
        })
        .collect::<Vec<_>>();
    let heading = theme::skeleton_text(
        "brain-skeleton-heading",
        px(88.0),
        TYPE_SECONDARY,
        &rush,
        cx,
    );
    let group = v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .px(theme::GROUP_INSET)
                .min_h(px(MARK))
                .child(heading),
        )
        .child(theme::grouped_rows(rows, &rush));
    page("brain-loading", vec![group.into_any_element()], padding)
}

/// A centred message, with an optional action.
pub(super) fn notice(
    title: &'static str,
    detail: impl Into<SharedString>,
    action: Option<AnyElement>,
    rush: RushTheme,
    padding: gpui::Pixels,
) -> AnyElement {
    theme::notice(title, detail, action, &rush)
        .p(padding)
        .into_any_element()
}

/// A source that failed to load, with a retry.
pub(super) fn load_error(
    id: &'static str,
    title: &'static str,
    detail: String,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    rush: RushTheme,
    padding: gpui::Pixels,
) -> AnyElement {
    theme::load_failed(id, title, &detail, on_retry, &rush)
        .p(padding)
        .into_any_element()
}

/// A one-line note over the groups, such as a secondary source that failed.
pub(super) fn inline_note(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    theme::error_line(&text.into(), &rush)
        .px(theme::GROUP_INSET)
        .into_any_element()
}

/// The inspector frame: a header row with its title and Close, then a scrolling body.
/// Docked it is a column split off by `hair`; floating it is a `raised` layer with
/// `shadowFloat`.
pub(super) fn inspector(
    id: &'static str,
    title: String,
    body: Vec<AnyElement>,
    floating: bool,
    view: gpui::WeakEntity<BrainView>,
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
                this.when(!rush.native_toolbar, |panel| panel.bg(rush.canvas))
                    .border_l_1()
                    .border_color(rush.hair)
            }
        })
        .child(
            h_flex()
                .h(WINDOW_HEADER_HEIGHT)
                .flex_shrink_0()
                .pl_5()
                .pr_2()
                .gap_2()
                .items_center()
                .child(
                    theme::toolbar_title(div())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rush.text)
                        .child(title),
                )
                .child(theme::glass_button(
                    "brain-inspector-close",
                    KitIcon::X,
                    "Close",
                    move |window, cx| {
                        let _ = view.update(cx, |this, cx| this.select(None, window, cx));
                    },
                )),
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
    panel.into_any_element()
}

/// A tab's page with its inspector, `share` of it on screen: a column beside the page, or a
/// layer over it when `floating`.
pub(super) fn with_inspector(
    page: impl IntoElement,
    inspector: Option<AnyElement>,
    share: f32,
    floating: bool,
) -> AnyElement {
    let panel = inspector.and_then(|panel| theme::side_panel(share, px(INSPECTOR_WIDTH), panel));
    if floating {
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(page)
            .when_some(panel, |this, panel| {
                this.child(panel.absolute().top_0().right_0().bottom_0())
            })
            .into_any_element()
    } else {
        h_flex()
            .size_full()
            .child(page)
            .children(panel)
            .into_any_element()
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
            .prose_size(TYPE_HEADLINE)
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
        .rounded(RADIUS_SM)
        .bg(rush.fill)
        .font_family(MONO_FONT_FAMILY)
        .type_size(TYPE_SECONDARY)
        .child(span.text)
        .into_any_element()
}

/// Body text in the inspector.
pub(super) fn body_text(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .prose_size(TYPE_BODY)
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
            let connector = |show: bool| div().w(px(1.0)).when(show, |this| this.bg(rush.hair2));
            h_flex()
                .w_full()
                .items_stretch()
                .gap_2()
                .child(
                    v_flex()
                        .w(px(MARK))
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
                                        .type_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(step.line),
                                )
                                .when_some(step.time, |this, time| {
                                    this.child(
                                        h_flex()
                                            .h(px(24.0))
                                            .flex_shrink_0()
                                            .items_center()
                                            .child(self::time(time).text_color(rush.text_subtle)),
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
        .type_size(TYPE_MICRO)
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
                .when(index > 0, |this| {
                    this.ml(px(-STACK_AVATAR * STACK_OVERLAP_SHARE))
                })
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
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(format!("+{}", ids.len() - shown)),
            )
        })
        .into_any_element()
}

/// Makes a list row keyboard-reachable: a Tab stop with a ring when focused from the
/// keyboard. GPUI turns Enter and Space on a focused element into its click. Rows keep a clear
/// 1px border so the ring does not move them; take 1px off their padding.
pub(super) fn activatable<T>(
    row: T,
    rush: RushTheme,
    cx: &mut gpui::Context<BrainView>,
    action: impl Fn(&mut BrainView, &mut Window, &mut gpui::Context<BrainView>) + 'static,
) -> T
where
    T: InteractiveElement + StatefulInteractiveElement + Styled,
{
    row.keyboard_stop()
        // A press hands focus to the page, so Esc and `/` reach it and the search lets go.
        .on_any_mouse_down(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
        }))
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rush.focus_edge()))
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
}
