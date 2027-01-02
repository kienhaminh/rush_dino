//! Shared layout helpers for the Brain (Skills) page and its inspector.

use gpui::{
    AnyElement, App, ClickEvent, FontWeight, InteractiveElement, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px,
    relative,
};
use gpui_component::{Icon, h_flex, scroll::ScrollableElement as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::platform::fonts::MONO_FONT_FAMILY;
use crate::shell::WINDOW_HEADER_HEIGHT;
use crate::theme::{
    self, KeyboardStop as _, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY,
};

use super::{BrainView, INSPECTOR_WIDTH, Selected};
use crate::theme::TypeScale as _;

const ROW_REACH: f32 = 9.0;
const COLUMN_MAX_WIDTH: f32 = 960.0;
const TILE: f32 = 40.0;
const SECTION_SHOWN: usize = 6;
const ITEM_MIN_WIDTH: f32 = 320.0;
const ITEM_GAP: f32 = 6.0;

pub(super) struct Item {
    pub tile: AnyElement,
    pub title: SharedString,
    pub detail: SharedString,
    pub tags: Vec<AnyElement>,
    pub control: Option<AnyElement>,
}

impl Item {
    pub fn new(
        tile: AnyElement,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> Self {
        Self {
            tile,
            title: title.into(),
            detail: detail.into(),
            tags: Vec::new(),
            control: None,
        }
    }

    pub fn content(self, rush: RushTheme) -> gpui::Div {
        h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .items_center()
            .child(self.tile)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(self.title),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(self.detail),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .items_center()
                    .children(self.tags)
                    .children(self.control),
            )
    }
}

pub(super) fn icon_tile(icon: KitIcon, rush: RushTheme) -> AnyElement {
    let icon = Icon::new(icon).size(theme::ICON_TILE).text_color(rush.icon);
    h_flex()
        .size(px(TILE))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_MD)
        .bg(rush.fill)
        .child(icon)
        .into_any_element()
}

pub(super) struct Shown {
    pub key: String,
    pub open: bool,
    pub all: bool,
    pub folded: bool,
}

pub(super) fn section_grid(
    title: impl Into<SharedString>,
    shown: Shown,
    mut items: Vec<AnyElement>,
    rush: RushTheme,
    cx: &mut gpui::Context<BrainView>,
) -> AnyElement {
    let Shown {
        key,
        open,
        all,
        folded,
    } = shown;
    let count = items.len();
    let first = match (all, folded) {
        (true, _) => count,
        (_, true) => 0,
        _ => count.min(SECTION_SHOWN),
    };
    let rest = items.split_off(first);
    let id = format!("brain-section-{key}");
    let line = h_flex().min_w_0().gap_1p5().items_center().child(
        div()
            .min_w_0()
            .truncate()
            .type_size(TYPE_HEADLINE)
            .font_weight(FontWeight::MEDIUM)
            .text_color(rush.text)
            .child(title.into()),
    );
    let heading = if rest.is_empty() {
        line.py_1().into_any_element()
    } else {
        let line = line
            .child(
                Icon::new(theme::disclosure_icon(open))
                    .size(theme::ICON_MD)
                    .flex_shrink_0()
                    .text_color(rush.icon),
            )
            .child(time(count.to_string()).text_color(rush.text_subtle));
        let row = div()
            .id(id.clone())
            .max_w_full()
            .px(px(ROW_REACH - 1.0))
            .py(px(3.0))
            .child(line);
        h_flex()
            .mx(px(-ROW_REACH))
            .child(activatable(
                theme::pick_row(row, false, &rush),
                rush,
                cx,
                move |this, _, cx| this.toggle(&key, cx),
            ))
            .into_any_element()
    };
    v_flex()
        .w_full()
        .gap_2()
        .child(heading)
        .child(
            v_flex()
                .w_full()
                .when(first > 0, |this| this.child(columns(items)))
                .when(!rest.is_empty(), |this| {
                    this.child(theme::reveal(format!("{id}-rest"), open, columns(rest)))
                }),
        )
        .into_any_element()
}

fn columns(items: Vec<AnyElement>) -> gpui::Div {
    let odd = items.len() % 2 == 1;
    let cell = || {
        div()
            .flex_grow(1.0)
            .flex_basis(relative(0.5))
            .min_w(px(ITEM_MIN_WIDTH))
            .px(px(ITEM_GAP))
    };
    h_flex()
        .mx(px(-ROW_REACH - ITEM_GAP))
        .flex_wrap()
        .items_start()
        .children(items.into_iter().map(|item| cell().child(item)))
        .when(odd, |this| this.child(cell()))
}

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
                    .gap_8()
                    .p(padding)
                    .children(groups),
            ),
        )
        .into_any_element()
}

pub(super) fn list_item(
    id: impl Into<SharedString>,
    item: Selected,
    selected: bool,
    content: Item,
    rush: RushTheme,
    cx: &mut gpui::Context<BrainView>,
) -> AnyElement {
    let row = item_frame(id).child(content.content(rush));
    activatable(
        theme::pick_row(row, selected, &rush),
        rush,
        cx,
        move |this, window, cx| {
            let toggled = (this.selected.as_ref() != Some(&item)).then(|| item.clone());
            this.select(toggled, window, cx);
        },
    )
    .into_any_element()
}

fn plain_item(id: impl Into<SharedString>, content: impl IntoElement) -> AnyElement {
    item_frame(id)
        .border_1()
        .border_color(gpui::transparent_black())
        .child(content)
        .into_any_element()
}

fn item_frame(id: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div().id(id.into()).w_full().px(px(ROW_REACH - 1.0)).py_2()
}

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

fn time(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .type_size(TYPE_MICRO)
        .tabular_nums()
        .child(text.into())
}

pub(super) fn mono(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .font_family(MONO_FONT_FAMILY)
        .type_size(TYPE_MICRO)
        .child(text.into())
}

pub(super) fn section(title: &'static str, rows: Vec<AnyElement>, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(theme::detail_heading(title, &rush))
        .child(v_flex().w_full().children(rows))
        .into_any_element()
}

pub(super) fn facts(title: &'static str, rows: Vec<AnyElement>, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(theme::detail_heading(title, &rush))
        .child(theme::grouped_rows(rows, &rush))
        .into_any_element()
}

pub(super) fn loading(padding: gpui::Pixels, rush: RushTheme, cx: &App) -> AnyElement {
    let items = (0..8)
        .map(|n: usize| {
            plain_item(
                format!("brain-loading-{n}"),
                theme::skeleton_row(
                    "brain-skeleton",
                    n,
                    Some(px(TILE)),
                    TYPE_BODY,
                    Some(TYPE_SECONDARY),
                    &rush,
                    cx,
                ),
            )
        })
        .collect::<Vec<_>>();
    let heading = theme::skeleton_text(
        "brain-skeleton-heading",
        px(120.0),
        TYPE_HEADLINE,
        &rush,
        cx,
    );
    let group = v_flex()
        .w_full()
        .gap_2()
        .child(div().py_1().child(heading))
        .child(columns(items));
    page("brain-loading", vec![group.into_any_element()], padding)
}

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
                this.bg(rush.canvas).border_l_1().border_color(rush.hair)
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
                .child(
                    crate::shell::header_icon_button("brain-inspector-close", KitIcon::X, "Close")
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.select(None, window, cx));
                        }),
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
    panel.into_any_element()
}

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

pub(super) fn quote(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .w_full()
        .prose_size(TYPE_HEADLINE)
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text)
        .child(text.into())
        .into_any_element()
}

pub(super) fn body_text(text: impl Into<SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .prose_size(TYPE_BODY)
        .text_color(rush.text_muted)
        .child(text.into())
        .into_any_element()
}

fn activatable<T>(
    row: T,
    rush: RushTheme,
    cx: &mut gpui::Context<BrainView>,
    action: impl Fn(&mut BrainView, &mut Window, &mut gpui::Context<BrainView>) + 'static,
) -> T
where
    T: InteractiveElement + StatefulInteractiveElement + Styled,
{
    row.keyboard_stop()
        .on_any_mouse_down(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
        }))
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rush.focus_edge()))
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
}
