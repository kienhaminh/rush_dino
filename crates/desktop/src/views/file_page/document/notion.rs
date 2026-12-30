//! Shared Notion-style page header and Markdown reading view for Space documents and revisions.

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    h_flex,
    highlighter::HighlightTheme,
    text::{TextView, TextViewStyle},
    v_flex,
};

use crate::models::markdown::{FrontmatterProp, FrontmatterValue};
use crate::theme::TypeScale as _;
use crate::theme::{
    RushTheme, SmoothHoverExt as _, TYPE_BODY, TYPE_HEADING, TYPE_MICRO, TYPE_SECONDARY, TagTone,
    tag,
};

/// Comfortable Notion-like reading and editing column width.
pub(super) const NOTION_PAGE_MAX_WIDTH: Pixels = px(720.0);

type ToggleHandler = Box<dyn Fn(&mut Window, &mut App) + 'static>;

/// Renders a clean Notion-style page title and frontmatter properties block.
pub(super) fn render_page_header(
    title: Option<&str>,
    properties: &[FrontmatterProp],
    collapsed: bool,
    toggle_id: Option<&'static str>,
    on_toggle: Option<ToggleHandler>,
    rush: RushTheme,
) -> Option<AnyElement> {
    if title.is_none() && properties.is_empty() {
        return None;
    }

    let show_rows = !collapsed && !properties.is_empty();
    let toggle_label = if collapsed {
        format!(
            "Show {} {}",
            properties.len(),
            if properties.len() == 1 {
                "property"
            } else {
                "properties"
            }
        )
    } else {
        "Hide properties".to_owned()
    };

    Some(
        v_flex()
            .w_full()
            .when_some(title, |col, title| {
                col.child(
                    div()
                        .type_size(TYPE_HEADING)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rush.text)
                        .mb(if properties.is_empty() {
                            px(16.0)
                        } else {
                            px(14.0)
                        })
                        .child(title.to_owned()),
                )
            })
            .when(!properties.is_empty(), |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .gap_1p5()
                        .pb_4()
                        .mb_5()
                        .border_b_1()
                        .border_color(rush.hair)
                        .when(show_rows, |list| {
                            list.children(properties.iter().map(|prop| {
                                let value =
                                    match &prop.value {
                                        FrontmatterValue::Text(text) => div()
                                            .type_size(TYPE_SECONDARY)
                                            .text_color(rush.text)
                                            .child(text.clone())
                                            .into_any_element(),
                                        FrontmatterValue::Tags(items) => h_flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(items.iter().map(|item| {
                                                tag(item.clone(), TagTone::Neutral, &rush)
                                            }))
                                            .into_any_element(),
                                    };
                                h_flex()
                                    .w_full()
                                    .items_start()
                                    .gap_3()
                                    .py(px(2.0))
                                    .child(
                                        div()
                                            .w(px(124.0))
                                            .flex_shrink_0()
                                            .truncate()
                                            .type_size(TYPE_SECONDARY)
                                            .text_color(rush.text_subtle)
                                            .child(prop.key.clone()),
                                    )
                                    .child(div().flex_1().min_w_0().child(value))
                            }))
                        })
                        .when_some(on_toggle, |list, handler| {
                            let id = SharedString::from(toggle_id.unwrap_or("notion-props-toggle"));
                            list.child(
                                div()
                                    .id(id)
                                    .pt(if show_rows { px(4.0) } else { px(0.0) })
                                    .cursor_pointer()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .smooth()
                                    .hover_text(rush.text)
                                    .on_click(move |_, window, cx| handler(window, cx))
                                    .child(toggle_label),
                            )
                        }),
                )
            })
            .into_any_element(),
    )
}

/// Renders a Markdown body with Notion-like prose line height and theme syntax highlighting.
pub(super) fn render_notion_markdown_body(
    id: &'static str,
    markdown: String,
    rush: RushTheme,
    on_link: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
) -> AnyElement {
    markdown_body(id, markdown, rush, TYPE_BODY, on_link)
}

pub(super) fn markdown_body(
    id: &'static str,
    markdown: String,
    rush: RushTheme,
    size: Pixels,
    on_link: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
) -> AnyElement {
    let style = TextViewStyle {
        is_dark: rush.is_dark,
        highlight_theme: if rush.is_dark {
            HighlightTheme::default_dark()
        } else {
            HighlightTheme::default_light()
        },
        ..Default::default()
    };
    div()
        .w_full()
        .prose_size(size)
        .text_color(rush.text)
        .child(
            TextView::markdown(id, markdown)
                .on_link_click(move |href, _, window, cx| on_link(href, window, cx))
                .selectable(true)
                .style(style),
        )
        .into_any_element()
}
