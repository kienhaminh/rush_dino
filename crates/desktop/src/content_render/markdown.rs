use std::ops::Range;

use gpui::{
    AnyElement, FontStyle, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ParentElement as _, SharedString, StrikethroughStyle, Styled as _, StyledText, UnderlineStyle,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use markdown::{ParseOptions, mdast::Node, to_mdast};

use crate::fonts::DISPLAY_FONT_FAMILY;
use crate::theme::{
    ICON_SM, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY, TYPE_TITLE, TypeScale as _,
};

use super::render_mono_source;

#[derive(Debug, Clone, PartialEq, Eq)]
struct InlineRun {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    fn from_marker(marker: &str) -> Option<Self> {
        match marker.trim().to_ascii_uppercase().as_str() {
            "[!NOTE]" => Some(Self::Note),
            "[!TIP]" => Some(Self::Tip),
            "[!IMPORTANT]" => Some(Self::Important),
            "[!WARNING]" => Some(Self::Warning),
            "[!CAUTION]" => Some(Self::Caution),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }

    fn icon(self) -> KitIcon {
        match self {
            Self::Note => KitIcon::Info,
            Self::Tip => KitIcon::Sparkles,
            Self::Important => KitIcon::Bookmark,
            Self::Warning => KitIcon::TriangleAlert,
            Self::Caution => KitIcon::OctagonAlert,
        }
    }
}

/// Renders a GFM Markdown fragment using RushDino's typography, callouts, checklists,
/// and link interaction rules.
pub fn render_markdown(element_id: SharedString, source: &str, rush: RushTheme) -> AnyElement {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return div().into_any_element();
    }
    let root = match to_mdast(trimmed, &ParseOptions::gfm()) {
        Ok(node) => node,
        Err(_) => {
            return div()
                .w_full()
                .min_w_0()
                .prose_size(TYPE_BODY)
                .text_color(rush.text)
                .child(trimmed.to_owned())
                .into_any_element();
        }
    };
    let children = match root {
        Node::Root(r) => r.children,
        other => vec![other],
    };
    render_block_list(element_id, &children, 0, rush)
}

/// Renders single-paragraph inline Markdown (bold, italic, inline code, links) for table cells
/// and compact cards without raw `TextView`.
pub fn render_inline_markdown(
    element_id: SharedString,
    source: &str,
    rush: RushTheme,
) -> AnyElement {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return div().child(" ").into_any_element();
    }
    let root = match to_mdast(trimmed, &ParseOptions::gfm()) {
        Ok(Node::Root(r)) => r.children,
        _ => {
            return div()
                .min_w_0()
                .text_color(rush.text)
                .child(trimmed.to_owned())
                .into_any_element();
        }
    };
    if let Some(Node::Paragraph(p)) = root.first() {
        return render_inline_nodes(element_id, &p.children, rush, false);
    }
    render_block_list(element_id, &root, 0, rush)
}

fn render_block_list(
    element_id: SharedString,
    nodes: &[Node],
    depth: usize,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .children(nodes.iter().enumerate().map(|(ix, node)| {
            render_block_node(
                SharedString::from(format!("{element_id}-b{ix}")),
                node,
                depth,
                rush,
            )
        }))
        .into_any_element()
}

fn render_block_node(
    element_id: SharedString,
    node: &Node,
    depth: usize,
    rush: RushTheme,
) -> AnyElement {
    match node {
        Node::Paragraph(p) => div()
            .w_full()
            .min_w_0()
            .prose_size(TYPE_BODY)
            .text_color(rush.text)
            .child(render_inline_nodes(element_id, &p.children, rush, true))
            .into_any_element(),

        Node::Heading(h) => {
            let content = render_inline_nodes(element_id, &h.children, rush, true);
            match h.depth {
                1 => div()
                    .w_full()
                    .min_w_0()
                    .pb_1()
                    .border_b_1()
                    .border_color(rush.hair)
                    .font_family(DISPLAY_FONT_FAMILY)
                    .type_size(TYPE_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text)
                    .child(content)
                    .into_any_element(),
                2 => div()
                    .w_full()
                    .min_w_0()
                    .pt_1()
                    .font_family(DISPLAY_FONT_FAMILY)
                    .type_size(TYPE_HEADLINE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text)
                    .child(content)
                    .into_any_element(),
                3 => div()
                    .w_full()
                    .min_w_0()
                    .type_size(TYPE_BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text)
                    .child(content)
                    .into_any_element(),
                _ => div()
                    .w_full()
                    .min_w_0()
                    .type_size(TYPE_SECONDARY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text_muted)
                    .child(content)
                    .into_any_element(),
            }
        }

        Node::Blockquote(bq) => render_blockquote(element_id, &bq.children, depth, rush),

        Node::List(list) => v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .children(list.children.iter().enumerate().map(|(ix, item)| {
                let item_id = SharedString::from(format!("{element_id}-li{ix}"));
                let index_num = list.start.unwrap_or(1) + ix as u32;
                render_list_item(item_id, item, list.ordered, index_num, depth, rush)
            }))
            .into_any_element(),

        Node::Code(code) => div()
            .w_full()
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(rush.border)
            .overflow_hidden()
            .child(render_mono_source(element_id, &code.value, rush))
            .into_any_element(),

        Node::ThematicBreak(_) => div()
            .w_full()
            .h(px(1.0))
            .my_1()
            .bg(rush.hair)
            .into_any_element(),

        Node::Table(table) => render_nested_table(element_id, &table.children, rush),

        Node::Html(html) => div()
            .w_full()
            .min_w_0()
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .child(html.value.clone())
            .into_any_element(),

        _ => div().into_any_element(),
    }
}

fn render_list_item(
    element_id: SharedString,
    node: &Node,
    ordered: bool,
    index_num: u32,
    depth: usize,
    rush: RushTheme,
) -> AnyElement {
    let Node::ListItem(item) = node else {
        return render_block_node(element_id, node, depth + 1, rush);
    };

    let marker: AnyElement = if let Some(checked) = item.checked {
        div()
            .mt(px(3.0))
            .size(px(14.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(RADIUS_SM)
            .when(checked, |d| {
                d.bg(rush.accent).child(
                    Icon::new(KitIcon::Check)
                        .size(ICON_SM)
                        .text_color(rush.on_accent),
                )
            })
            .when(!checked, |d| {
                d.bg(rush.surface)
                    .border_1()
                    .border_color(rush.border_strong)
            })
            .into_any_element()
    } else if ordered {
        div()
            .min_w(px(20.0))
            .flex_shrink_0()
            .text_right()
            .prose_size(TYPE_BODY)
            .tabular_nums()
            .text_color(rush.text_subtle)
            .child(format!("{index_num}."))
            .into_any_element()
    } else {
        let dot = div()
            .mt(px(8.0))
            .size(px(5.0))
            .flex_shrink_0()
            .rounded(RADIUS_PILL);
        if depth.is_multiple_of(2) {
            dot.bg(rush.text_subtle).into_any_element()
        } else {
            dot.border_1()
                .border_color(rush.text_subtle)
                .into_any_element()
        }
    };

    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_2()
        .pl(px(if depth > 0 { 4.0 } else { 2.0 }))
        .child(marker)
        .child(div().flex_1().min_w_0().child(render_block_list(
            element_id,
            &item.children,
            depth + 1,
            rush,
        )))
        .into_any_element()
}

fn extract_callout(children: &[Node]) -> Option<(CalloutKind, Vec<Node>)> {
    let first = children.first()?;
    let Node::Paragraph(p) = first else {
        return None;
    };
    let first_inline = p.children.first()?;
    let Node::Text(txt) = first_inline else {
        return None;
    };

    let (first_line, rest_first_line) = txt
        .value
        .split_once('\n')
        .map_or((txt.value.as_str(), ""), |(a, b)| (a, b));
    let kind = CalloutKind::from_marker(first_line)?;

    let mut stripped_children = children.to_vec();
    if let Node::Paragraph(first_para) = &mut stripped_children[0] {
        if rest_first_line.trim().is_empty() {
            first_para.children.remove(0);
            while let Some(Node::Break(_)) = first_para.children.first() {
                first_para.children.remove(0);
            }
        } else if let Node::Text(first_txt) = &mut first_para.children[0] {
            first_txt.value = rest_first_line.to_owned();
        }
        if first_para.children.is_empty() {
            stripped_children.remove(0);
        }
    }
    Some((kind, stripped_children))
}

fn render_blockquote(
    element_id: SharedString,
    children: &[Node],
    depth: usize,
    rush: RushTheme,
) -> AnyElement {
    if let Some((kind, body_nodes)) = extract_callout(children) {
        let (bg, border, accent) = match kind {
            CalloutKind::Note => (
                rush.accent_surface,
                rush.accent.opacity(0.45),
                rush.accent_text,
            ),
            CalloutKind::Tip => (
                rush.success_surface,
                rush.success.opacity(0.45),
                rush.success,
            ),
            CalloutKind::Important => (
                rush.accent_surface,
                rush.accent.opacity(0.6),
                rush.accent_text,
            ),
            CalloutKind::Warning => (
                rush.attention_surface,
                rush.attention.opacity(0.5),
                rush.attention,
            ),
            CalloutKind::Caution => (rush.danger_surface, rush.danger.opacity(0.5), rush.danger),
        };
        return v_flex()
            .w_full()
            .min_w_0()
            .p_3()
            .gap_1p5()
            .rounded(RADIUS_MD)
            .bg(bg)
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .type_size(TYPE_MICRO)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accent)
                    .child(Icon::new(kind.icon()).size(ICON_SM).text_color(accent))
                    .child(kind.label()),
            )
            .when(!body_nodes.is_empty(), |col| {
                col.child(render_block_list(element_id, &body_nodes, depth + 1, rush))
            })
            .into_any_element();
    }

    div()
        .w_full()
        .min_w_0()
        .pl_3()
        .py_0p5()
        .border_l_2()
        .border_color(rush.accent.opacity(0.45))
        .text_color(rush.text_muted)
        .child(render_block_list(element_id, children, depth + 1, rush))
        .into_any_element()
}

fn render_nested_table(element_id: SharedString, rows: &[Node], rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .min_w_0()
        .rounded(RADIUS_MD)
        .bg(rush.surface)
        .border_1()
        .border_color(rush.border)
        .overflow_hidden()
        .children(rows.iter().enumerate().filter_map(|(r_ix, row)| {
            let Node::TableRow(tr) = row else {
                return None;
            };
            let is_head = r_ix == 0;
            Some(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .when(is_head, |r| r.bg(rush.item))
                    .when(r_ix > 0, |r| r.border_t_1().border_color(rush.hair))
                    .children(tr.children.iter().enumerate().filter_map(|(c_ix, cell)| {
                        let Node::TableCell(tc) = cell else {
                            return None;
                        };
                        let cid = SharedString::from(format!("{element_id}-r{r_ix}-c{c_ix}"));
                        Some(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_2p5()
                                .py_1p5()
                                .type_size(TYPE_MICRO)
                                .tabular_nums()
                                .when(is_head, |c| {
                                    c.font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rush.text_muted)
                                })
                                .when(!is_head, |c| c.text_color(rush.text))
                                .child(render_inline_nodes(cid, &tc.children, rush, true)),
                        )
                    })),
            )
        }))
        .into_any_element()
}

fn collect_inline_run(nodes: &[Node], rush: RushTheme) -> InlineRun {
    let mut run = InlineRun {
        text: String::new(),
        highlights: Vec::new(),
        links: Vec::new(),
    };
    push_inline_nodes(nodes, rush, HighlightStyle::default(), &mut run);
    run
}

fn push_inline_nodes(
    nodes: &[Node],
    rush: RushTheme,
    inherited: HighlightStyle,
    run: &mut InlineRun,
) {
    for node in nodes {
        match node {
            Node::Text(t) => {
                let start = run.text.len();
                run.text.push_str(&t.value);
                let end = run.text.len();
                if end > start && inherited != HighlightStyle::default() {
                    run.highlights.push((start..end, inherited));
                }
            }
            Node::Break(_) => {
                run.text.push('\n');
            }
            Node::InlineCode(code) => {
                let start = run.text.len();
                run.text.push_str(&code.value);
                let end = run.text.len();
                if end > start {
                    run.highlights.push((
                        start..end,
                        HighlightStyle {
                            background_color: Some(rush.fill),
                            color: Some(rush.accent_text),
                            ..inherited
                        },
                    ));
                }
            }
            Node::Strong(strong) => {
                let style = HighlightStyle {
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..inherited
                };
                push_inline_nodes(&strong.children, rush, style, run);
            }
            Node::Emphasis(em) => {
                let style = HighlightStyle {
                    font_style: Some(FontStyle::Italic),
                    ..inherited
                };
                push_inline_nodes(&em.children, rush, style, run);
            }
            Node::Delete(del) => {
                let style = HighlightStyle {
                    color: Some(rush.text_subtle),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(rush.text_subtle),
                    }),
                    ..inherited
                };
                push_inline_nodes(&del.children, rush, style, run);
            }
            Node::Link(link) => {
                let style = HighlightStyle {
                    color: Some(rush.accent_text),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(rush.accent_text.opacity(0.6)),
                        wavy: false,
                    }),
                    ..inherited
                };
                let start = run.text.len();
                push_inline_nodes(&link.children, rush, style, run);
                let end = run.text.len();
                if end > start && !link.url.trim().is_empty() {
                    run.links.push((start..end, link.url.clone()));
                }
            }
            Node::Image(img) => {
                let start = run.text.len();
                let label = if img.alt.trim().is_empty() {
                    img.url.as_str()
                } else {
                    img.alt.as_str()
                };
                run.text.push_str(label);
                let end = run.text.len();
                if end > start {
                    run.highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(rush.accent_text),
                            ..inherited
                        },
                    ));
                    if !img.url.trim().is_empty() {
                        run.links.push((start..end, img.url.clone()));
                    }
                }
            }
            Node::Html(html) => {
                let start = run.text.len();
                run.text.push_str(&html.value);
                let end = run.text.len();
                if end > start && inherited != HighlightStyle::default() {
                    run.highlights.push((start..end, inherited));
                }
            }
            _ => {}
        }
    }
}

fn render_inline_nodes(
    element_id: SharedString,
    nodes: &[Node],
    rush: RushTheme,
    interactive_links: bool,
) -> AnyElement {
    let run = collect_inline_run(nodes, rush);
    if run.text.is_empty() {
        return div().child(" ").into_any_element();
    }
    let styled = StyledText::new(run.text).with_highlights(run.highlights);
    if interactive_links && !run.links.is_empty() {
        let ranges: Vec<Range<usize>> = run.links.iter().map(|(r, _)| r.clone()).collect();
        let urls: Vec<String> = run.links.into_iter().map(|(_, u)| u).collect();
        InteractiveText::new(element_id, styled)
            .on_click(ranges, move |ix, _window, cx| {
                if let Some(url) = urls.get(ix) {
                    crate::views::links::open_message_link(url, cx);
                }
            })
            .into_any_element()
    } else {
        styled.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_inline_run_tracks_utf8_vietnamese_ranges_accurately() {
        let rush = RushTheme::light();
        let md = "Xin **chào** _tiếng Việt_ với `code_xanh` và [tài liệu](https://rushdino.app).";
        let Node::Root(root) = to_mdast(md, &ParseOptions::gfm()).unwrap() else {
            panic!("expected root");
        };
        let Node::Paragraph(p) = &root.children[0] else {
            panic!("expected paragraph");
        };
        let run = collect_inline_run(&p.children, rush);
        assert_eq!(run.text, "Xin chào tiếng Việt với code_xanh và tài liệu.");
        assert_eq!(run.links.len(), 1);
        assert_eq!(&run.text[run.links[0].0.clone()], "tài liệu");
        assert_eq!(run.links[0].1, "https://rushdino.app");

        let bold_span = run
            .highlights
            .iter()
            .find(|(_, s)| s.font_weight == Some(FontWeight::SEMIBOLD))
            .unwrap();
        assert_eq!(&run.text[bold_span.0.clone()], "chào");

        let italic_span = run
            .highlights
            .iter()
            .find(|(_, s)| s.font_style == Some(FontStyle::Italic))
            .unwrap();
        assert_eq!(&run.text[italic_span.0.clone()], "tiếng Việt");
    }

    #[test]
    fn extracts_github_callout_markers_and_gfm_checklists() {
        let md = "> [!WARNING]\n> Kiểm tra lại **quyền ghi**.\n\n- [x] Xong bước 1\n- [ ] Bước 2";
        let Node::Root(root) = to_mdast(md, &ParseOptions::gfm()).unwrap() else {
            panic!("expected root");
        };
        let Node::Blockquote(bq) = &root.children[0] else {
            panic!("expected blockquote");
        };
        let (kind, body) = extract_callout(&bq.children).expect("callout extracted");
        assert_eq!(kind, CalloutKind::Warning);
        assert_eq!(body.len(), 1);

        let Node::List(list) = &root.children[1] else {
            panic!("expected list");
        };
        let Node::ListItem(first) = &list.children[0] else {
            panic!("expected item");
        };
        let Node::ListItem(second) = &list.children[1] else {
            panic!("expected item");
        };
        assert_eq!(first.checked, Some(true));
        assert_eq!(second.checked, Some(false));
    }
}
