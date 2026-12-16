//! Dedicated RushDino rendering layer for Markdown, structured data (JSON/YAML/TOML/CSV/TSV),
//! and Mermaid diagrams using RushDino's typography, surface, and semantic palette tokens.

pub mod data;
pub mod markdown;
pub mod mermaid;
pub mod tree;

use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::mono_font;
use crate::theme::{
    ICON_SM, RADIUS_LG, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TagTone, TypeScale as _, tag,
};

pub(crate) fn card_shell(id: SharedString, rush: RushTheme) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .rounded(RADIUS_LG)
        .bg(rush.surface)
        .border_1()
        .border_color(rush.border)
        .overflow_hidden()
}

pub(crate) fn card_header(
    icon: KitIcon,
    title: impl Into<SharedString>,
    badge: Option<&str>,
    rush: RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .h(px(34.0))
        .px_3()
        .gap_2()
        .items_center()
        .bg(rush.item)
        .border_b_1()
        .border_color(rush.hair)
        .child(Icon::new(icon).size(ICON_SM).text_color(rush.accent_text))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .type_size(TYPE_SECONDARY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(title.into()),
        )
        .children(badge.map(|b| tag(b.to_owned(), TagTone::Neutral, &rush)))
}

pub(crate) fn render_mono_source(
    scroll_id: SharedString,
    source: &str,
    rush: RushTheme,
) -> AnyElement {
    let lines: Vec<String> = if source.is_empty() {
        vec![" ".to_owned()]
    } else {
        source.lines().map(str::to_owned).collect()
    };
    let line_count = lines.len();
    let gutter_digits = line_count.max(1).to_string().len();
    let gutter_width = px((gutter_digits as f32 * 8.0 + 10.0).max(24.0));

    div()
        .id(scroll_id)
        .w_full()
        .bg(rush.sunken)
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .px_3()
        .py_2p5()
        .child(
            v_flex()
                .min_w_full()
                .gap_0p5()
                .font(mono_font(FontWeight::NORMAL))
                .type_size(TYPE_MICRO)
                .children(lines.into_iter().enumerate().map(|(ix, line)| {
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_3()
                        .child(
                            div()
                                .w(gutter_width)
                                .flex_shrink_0()
                                .text_right()
                                .tabular_nums()
                                .text_color(rush.text_subtle)
                                .child(format!("{}", ix + 1)),
                        )
                        .child(div().whitespace_nowrap().text_color(rush.text).child(
                            if line.is_empty() {
                                " ".to_owned()
                            } else {
                                line
                            },
                        ))
                })),
        )
        .into_any_element()
}
