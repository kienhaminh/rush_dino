use gpui::{
    AnyElement, FontWeight, HighlightStyle, IntoElement, ParentElement as _, SharedString,
    StyleRefinement, Styled as _, div, prelude::FluentBuilder as _, rems,
};
use gpui_component::{
    Icon, h_flex,
    text::{TextView, TextViewStyle},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::theme::{
    ICON_SM, RADIUS_MD, RADIUS_SM, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY,
    TYPE_TITLE, TypeScale as _,
};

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum MarkdownChunk {
    Prose(String),
    Callout { kind: CalloutKind, body: String },
}

fn strip_up_to_three_spaces(line: &str) -> Option<&str> {
    let spaces = line.bytes().take_while(|b| *b == b' ').count();
    if spaces > 3 || line.as_bytes().get(spaces) == Some(&b'\t') {
        return None;
    }
    Some(&line[spaces..])
}

fn parse_fence_open(line: &str) -> Option<(char, usize)> {
    let rest = strip_up_to_three_spaces(line)?;
    let first = rest.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let len = rest.bytes().take_while(|b| *b == first as u8).count();
    if len < 3 {
        return None;
    }
    if first == '`' && rest[len..].contains('`') {
        return None;
    }
    Some((first, len))
}

fn is_fence_close(line: &str, fence_char: char, min_len: usize) -> bool {
    let Some(rest) = strip_up_to_three_spaces(line) else {
        return false;
    };
    let len = rest.bytes().take_while(|b| *b == fence_char as u8).count();
    len >= min_len && rest[len..].trim().is_empty()
}

fn strip_blockquote_marker(line: &str) -> Option<&str> {
    let rest = strip_up_to_three_spaces(line)?;
    let after_gt = rest.strip_prefix('>')?;
    Some(after_gt.strip_prefix(' ').unwrap_or(after_gt))
}

fn parse_callout_header(line: &str) -> Option<(CalloutKind, &str)> {
    let after_gt = strip_blockquote_marker(line)?;
    let trimmed = after_gt.trim_start();
    let (marker, tail) = match trimmed.split_once(char::is_whitespace) {
        Some((tok, rest)) => (tok, rest.trim_start()),
        None => (trimmed, ""),
    };
    CalloutKind::from_marker(marker).map(|kind| (kind, tail))
}

fn split_markdown_callouts(source: &str) -> Vec<MarkdownChunk> {
    let lines: Vec<&str> = source.lines().collect();
    let mut chunks = Vec::new();
    let mut prose_lines: Vec<&str> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if let Some((fc, flen)) = fence {
            prose_lines.push(line);
            if is_fence_close(line, fc, flen) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(opened) = parse_fence_open(line) {
            fence = Some(opened);
            prose_lines.push(line);
            i += 1;
            continue;
        }
        if let Some((kind, tail)) = parse_callout_header(line) {
            let prose = prose_lines.join("\n");
            prose_lines.clear();
            if !prose.trim().is_empty() {
                chunks.push(MarkdownChunk::Prose(prose.trim().to_owned()));
            }
            let mut body_lines: Vec<&str> = Vec::new();
            if !tail.is_empty() {
                body_lines.push(tail);
            }
            i += 1;
            while i < lines.len() {
                let Some(inner) = strip_blockquote_marker(lines[i]) else {
                    break;
                };
                body_lines.push(inner);
                i += 1;
            }
            let body = body_lines.join("\n").trim().to_owned();
            chunks.push(MarkdownChunk::Callout { kind, body });
            continue;
        }
        prose_lines.push(line);
        i += 1;
    }

    let trailing = prose_lines.join("\n");
    if !trailing.trim().is_empty() {
        chunks.push(MarkdownChunk::Prose(trailing.trim().to_owned()));
    }
    chunks
}

fn is_source_uri_line(line: &str) -> bool {
    line.strip_prefix("rushdino://source/").is_some_and(|id| {
        id.len() == 64
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn escape_markdown_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + 8);
    let bytes = line.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() && (bytes[idx] == b' ' || bytes[idx] == b'\t') {
        idx += 1;
    }
    let leading = &line[..idx];
    let has_indented_code_prefix = leading.contains('\t') || leading.len() >= 4;
    if has_indented_code_prefix {
        for ch in leading.chars() {
            if ch == '\t' {
                out.push_str("\u{00A0}\u{00A0}\u{00A0}\u{00A0}");
            } else {
                out.push('\u{00A0}');
            }
        }
    } else {
        out.push_str(leading);
    }

    let rest = &line[idx..];
    if rest.is_empty() {
        return out;
    }

    let mut content_start = 0;
    let first = rest.as_bytes()[0];
    if matches!(first, b'#' | b'-' | b'+' | b'=') {
        out.push('\\');
        out.push(first as char);
        content_start = 1;
    } else if first.is_ascii_digit() {
        let digits_end = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if let Some(&delim) = rest.as_bytes().get(digits_end)
            && (delim == b'.' || delim == b')')
        {
            out.push_str(&rest[..digits_end]);
            out.push('\\');
            out.push(delim as char);
            content_start = digits_end + 1;
        }
    }

    for ch in rest[content_start..].chars() {
        if matches!(
            ch,
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '~' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Converts raw operator message text into literal Markdown while preserving newlines and
/// turning standalone `rushdino://source/<sha256>` lines into clickable links.
pub fn operator_source_to_markdown(content: &str) -> String {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim_matches('\n');
    if trimmed.is_empty() {
        return String::new();
    }

    let mut blocks: Vec<String> = Vec::new();
    let mut current_lines: Vec<String> = Vec::new();

    for line in trimmed.split('\n') {
        if line.is_empty() {
            if !current_lines.is_empty() {
                blocks.push(current_lines.join("  \n"));
                current_lines.clear();
            }
            continue;
        }
        if is_source_uri_line(line) {
            current_lines.push(format!("[Open attachment]({line})"));
        } else {
            current_lines.push(escape_markdown_line(line));
        }
    }

    if !current_lines.is_empty() {
        blocks.push(current_lines.join("  \n"));
    }

    blocks.join("\n\n")
}

fn rush_prose_text_view(
    element_id: SharedString,
    source: String,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    let style = md_style
        .heading_font_size(|level, _| match level {
            1 => TYPE_TITLE,
            2 => TYPE_HEADLINE,
            3 => TYPE_BODY,
            _ => TYPE_SECONDARY,
        })
        .inline_code(HighlightStyle {
            background_color: Some(rush.fill),
            color: Some(rush.accent_text),
            ..Default::default()
        });

    div()
        .w_full()
        .min_w_0()
        .prose_size(TYPE_BODY)
        .text_color(rush.text)
        .child(
            TextView::markdown(element_id, source)
                .selectable(true)
                .style(style)
                .inline_code_style(
                    StyleRefinement::default()
                        .bg(rush.fill)
                        .text_color(rush.accent_text)
                        .rounded(RADIUS_SM),
                )
                .list_style(StyleRefinement::default().text_color(rush.text_subtle))
                .blockquote_style(
                    StyleRefinement::default()
                        .pl_3()
                        .py_0p5()
                        .border_l_2()
                        .border_color(rush.accent.opacity(0.45))
                        .text_color(rush.text_muted),
                )
                .on_link_click(|href, _, _, cx| {
                    crate::views::links::open_message_link(href.as_ref(), cx);
                }),
        )
        .into_any_element()
}

/// Renders a GFM Markdown fragment using RushDino's typography, selectable `TextView`,
/// bespoke GitHub Callout cards, and link interaction rules.
pub fn render_markdown(
    element_id: SharedString,
    source: &str,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return div().into_any_element();
    }

    let mut chunks = split_markdown_callouts(trimmed);
    if chunks.len() == 1
        && matches!(chunks.first(), Some(MarkdownChunk::Prose(_)))
        && let Some(MarkdownChunk::Prose(prose)) = chunks.pop()
    {
        return rush_prose_text_view(element_id, prose, rush, md_style);
    }

    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .children(chunks.into_iter().enumerate().map(|(ix, chunk)| {
            let chunk_id = SharedString::from(format!("{element_id}-c{ix}"));
            match chunk {
                MarkdownChunk::Prose(prose) => {
                    rush_prose_text_view(chunk_id, prose, rush, md_style.clone())
                }
                MarkdownChunk::Callout { kind, body } => {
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
                        CalloutKind::Caution => {
                            (rush.danger_surface, rush.danger.opacity(0.5), rush.danger)
                        }
                    };
                    v_flex()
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
                        .when(!body.is_empty(), |col| {
                            col.child(rush_prose_text_view(chunk_id, body, rush, md_style.clone()))
                        })
                        .into_any_element()
                }
            }
        }))
        .into_any_element()
}

/// Renders single-paragraph inline Markdown (bold, italic, inline code, links) for table cells
/// and compact cards with mouse drag text selection.
pub fn render_inline_markdown(
    element_id: SharedString,
    source: &str,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return div().child(" ").into_any_element();
    }
    let style = md_style
        .paragraph_gap(rems(0.25))
        .inline_code(HighlightStyle {
            background_color: Some(rush.fill),
            color: Some(rush.accent_text),
            ..Default::default()
        });
    div()
        .w_full()
        .min_w_0()
        .child(
            TextView::markdown(element_id, trimmed.to_owned())
                .selectable(true)
                .style(style)
                .inline_code_style(
                    StyleRefinement::default()
                        .bg(rush.fill)
                        .text_color(rush.accent_text)
                        .rounded(RADIUS_SM),
                )
                .on_link_click(|href, _, _, cx| {
                    crate::views::links::open_message_link(href.as_ref(), cx);
                }),
        )
        .into_any_element()
}

/// Renders literal operator text (and any standalone `rushdino://source/` attachment links)
/// using a selectable `TextView` so drag-highlight and Cmd+C copy work seamlessly.
pub fn render_selectable_operator_text(
    element_id: SharedString,
    content: &str,
    rush: RushTheme,
) -> AnyElement {
    let md = operator_source_to_markdown(content);
    if md.is_empty() {
        return div().into_any_element();
    }
    div()
        .w_full()
        .min_w_0()
        .prose_size(TYPE_BODY)
        .text_color(rush.text)
        .child(
            TextView::markdown(element_id, md)
                .selectable(true)
                .style(TextViewStyle::default().paragraph_gap(rems(0.45)))
                .on_link_click(|href, _, _, cx| {
                    crate::views::links::open_message_link(href.as_ref(), cx);
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contiguous_prose_paragraphs_stay_in_single_selectable_chunk() {
        let md = "Đoạn **một** tiếng Việt.\n\n## Tiêu đề\n\n- Mục 1\n- Mục 2\n\nĐoạn cuối với `code_xanh`.";
        let chunks = split_markdown_callouts(md);
        assert_eq!(chunks, vec![MarkdownChunk::Prose(md.to_owned())]);
    }

    #[test]
    fn extracts_github_callout_and_ignores_callout_markers_in_fenced_code() {
        let md = concat!(
            "Mở đầu tiếng Việt.\n\n",
            "> [!WARNING]\n",
            "> Kiểm tra lại **quyền ghi**.\n",
            "> Dòng thứ hai.\n\n",
            "```markdown\n",
            "> [!NOTE]\n",
            "> Đây là ví dụ trong code fence.\n",
            "```\n\n",
            "Kết thúc.",
        );
        let chunks = split_markdown_callouts(md);
        assert_eq!(
            chunks,
            vec![
                MarkdownChunk::Prose("Mở đầu tiếng Việt.".to_owned()),
                MarkdownChunk::Callout {
                    kind: CalloutKind::Warning,
                    body: "Kiểm tra lại **quyền ghi**.\nDòng thứ hai.".to_owned(),
                },
                MarkdownChunk::Prose(
                    "```markdown\n> [!NOTE]\n> Đây là ví dụ trong code fence.\n```\n\nKết thúc."
                        .to_owned()
                ),
            ]
        );
    }

    #[test]
    fn operator_source_to_markdown_escapes_syntax_preserves_utf8_and_links_sources() {
        let hex = "a".repeat(64);
        let input = format!(
            "Xin chào *bạn*, _người dùng_ và `tag`!\n\
             # Không phải heading\n\
             - Không phải list\n\
             1. Không phải ordered list\n\
             > Không phải quote\n    thụt 4 dấu cách\n\n\
             rushdino://source/{hex}"
        );
        let md = operator_source_to_markdown(&input);
        assert!(md.contains("Xin chào \\*bạn\\*, \\_người dùng\\_ và \\`tag\\`!  \n"));
        assert!(md.contains("\\# Không phải heading  \n"));
        assert!(md.contains("\\- Không phải list  \n"));
        assert!(md.contains("1\\. Không phải ordered list  \n"));
        assert!(md.contains("\\> Không phải quote  \n"));
        assert!(md.contains("\u{00A0}\u{00A0}\u{00A0}\u{00A0}thụt 4 dấu cách\n\n"));
        assert!(md.ends_with(&format!("[Open attachment](rushdino://source/{hex})")));
    }
}
