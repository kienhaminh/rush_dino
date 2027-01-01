//! Dedicated RushDino rendering layer for Markdown, structured data (JSON/YAML/TOML/CSV/TSV),
//! Mermaid diagrams, static HTML/SVG frames, and live Intelligent UI (`rushdino-jsx`) blocks
//! using RushDino's typography, surface, and semantic palette tokens.

pub mod chart;
pub mod data;
pub mod diagram;
pub mod fence;
pub mod frame;
pub mod live;
pub mod markdown;
pub mod mermaid;
pub mod tree;

pub(crate) use live::{UiSendHandler, render_ui_block};

use gpui::{
    AnyElement, App, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{clipboard::Clipboard, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::platform::fonts::mono_font;
use crate::theme::{RADIUS_LG, RushTheme, TYPE_MICRO, ThemeButton, TypeScale as _, corner_icon};

/// Shows a part's source in place of what it draws, and back. `shown` holds which one shows.
pub(crate) fn source_toggle(id: SharedString, shown: &Entity<bool>, cx: &App) -> ThemeButton {
    let (icon, label) = if *shown.read(cx) {
        (KitIcon::Eye, "Hide source")
    } else {
        (KitIcon::Code, "View source")
    };
    let shown = shown.clone();
    corner_icon(id, icon, label).on_click(move |_, _, cx| {
        shown.update(cx, |shown, cx| {
            *shown = !*shown;
            cx.notify();
        });
    })
}

/// Copies a part's source.
pub(crate) fn source_copy(id: SharedString, source: String) -> Clipboard {
    Clipboard::new(id)
        .value(source)
        .tooltip("Copy source")
        .accessibility_label("Copy source")
}

/// A part of a message set apart as one group (a record's fields, a part's source), with its
/// `buttons` in a column of their own at the top right, so none covers the content. It never
/// names its kind: the message says what it is.
pub(crate) fn part_frame(content: AnyElement, buttons: Vec<AnyElement>, rush: RushTheme) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .rounded(RADIUS_LG)
        .bg(rush.inset())
        .overflow_hidden()
        .child(div().flex_1().min_w_0().child(content))
        .child(
            h_flex()
                .flex_none()
                .gap_1()
                .pt_2p5()
                .pr_2()
                .children(buttons),
        )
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
