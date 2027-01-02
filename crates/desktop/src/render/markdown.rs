use super::fence::{
    Fence, FenceTracker, skip_code_span, strip_links_where, strip_up_to_three_spaces,
};
use gpui::{
    AnyElement, AppContext as _, Context, HighlightStyle, IntoElement, ParentElement as _,
    SharedString, StyleRefinement, Styled as _, div, px, rems,
};
use gpui_component::{
    text::{TextView, TextViewStyle},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::theme::{
    ActiveRushTheme as _, RADIUS_SM, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY, TYPE_TITLE, TagTone, TypeScale as _, callout,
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

/// The host a web address points at, for labels: `https://me@cdn.x.com:8443/a.png` -> `cdn.x.com`.
pub(crate) fn web_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match host.rsplit_once(':') {
        Some((name, port))
            if !name.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            name
        }
        _ => host,
    };
    host.to_ascii_lowercase()
}

fn is_web_url(url: &str) -> bool {
    let lower = url
        .trim_start_matches('<')
        .get(..8)
        .unwrap_or("")
        .to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Web images in Markdown become links to them. The app never loads a web image (fetching one
/// would tell its host that the message was opened), so a link gives the reader something to
/// open in the browser instead of an empty box. Code spans and fenced code stay as written.
pub(crate) fn web_images_as_links(source: &str) -> std::borrow::Cow<'_, str> {
    if !source.contains("![") {
        return std::borrow::Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    let mut changed = false;
    let mut fences = FenceTracker::default();
    for line in source.split_inclusive('\n') {
        if fences.is_fenced(line) {
            out.push_str(line);
            continue;
        }
        changed |= web_images_as_links_in_line(line, &mut out);
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(source)
    }
}

fn web_images_as_links_in_line(line: &str, out: &mut String) -> bool {
    let bytes = line.as_bytes();
    let mut copied = 0;
    let mut i = 0;
    let mut changed = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => i = skip_code_span(bytes, i),
            b'!' if bytes.get(i + 1) == Some(&b'[') => {
                let Some(image) = parse_web_image(line, i) else {
                    i += 1;
                    continue;
                };
                out.push_str(&line[copied..i]);
                let inside_link = i > 0
                    && bytes[i - 1] == b'['
                    && (i < 2 || bytes[i - 2] != b'!')
                    && line[image.end..].starts_with("](");
                let label = if image.alt.trim().is_empty() {
                    format!("Image from {}", web_host(image.url))
                } else if inside_link {
                    image.alt.trim().to_owned()
                } else {
                    format!("Image: {}", image.alt.trim())
                };
                let label = label.replace('[', "\\[");
                if inside_link {
                    out.push_str(&label);
                } else {
                    out.push('[');
                    out.push_str(&label);
                    out.push_str("](");
                    out.push_str(image.target);
                    out.push(')');
                }
                i = image.end;
                copied = i;
                changed = true;
            }
            _ => i += 1,
        }
    }
    out.push_str(&line[copied.min(line.len())..]);
    changed
}

fn with_web_images_as_links(source: String) -> String {
    let source = match web_images_as_links(&source) {
        std::borrow::Cow::Owned(rewritten) => rewritten,
        std::borrow::Cow::Borrowed(_) => source,
    };
    match strip_unopenable_links(&source) {
        std::borrow::Cow::Owned(cleaned) => cleaned,
        std::borrow::Cow::Borrowed(_) => source,
    }
}

/// Replaces `[label](href)` with plain `label` when `href` cannot be opened by the desktop
/// app (neither a valid `rushdino://source/` attachment nor an allowed `message_link`).
/// Code fences, inline code spans, and `![alt](url)` images stay untouched.
pub(crate) fn strip_unopenable_links(source: &str) -> std::borrow::Cow<'_, str> {
    if !source.contains("](") {
        return std::borrow::Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    let mut changed = false;
    let mut fences = FenceTracker::default();
    for line in source.split_inclusive('\n') {
        if fences.is_fenced(line) {
            out.push_str(line);
            continue;
        }
        changed |= strip_unopenable_links_in_line(line, &mut out);
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(source)
    }
}

pub(crate) fn is_link_openable(href: &str) -> bool {
    let href = href.trim();
    let href = href
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(href);
    crate::client::cache::context::source_link_id(href).is_some()
        || !matches!(
            crate::models::spaces::message_link(href),
            crate::models::spaces::MessageLink::Ignored
        )
}

fn strip_unopenable_links_in_line(line: &str, out: &mut String) -> bool {
    strip_links_where(line, out, |link| !is_link_openable(link.target))
}

struct WebImage<'a> {
    alt: &'a str,
    /// The destination and optional title, as written between the parentheses.
    target: &'a str,
    url: &'a str,
    end: usize,
}

/// An inline `![alt](https://… "title")` starting at `start`, when its address is on the web.
fn parse_web_image(line: &str, start: usize) -> Option<WebImage<'_>> {
    let bytes = line.as_bytes();
    let alt_start = start + 2;
    let alt_end = alt_start + line[alt_start..].find(']')?;
    if bytes.get(alt_end + 1) != Some(&b'(') {
        return None;
    }
    let target_start = alt_end + 2;
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut i = target_start;
    while i < bytes.len() {
        let b = bytes[i];
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'\\') => i += 1,
            (None, b'"' | b'\'') if bytes[i - 1].is_ascii_whitespace() => quote = Some(b),
            (None, b'(') => depth += 1,
            (None, b')') if depth == 0 => break,
            (None, b')') => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let target = line[target_start..i].trim();
    let url = target
        .strip_prefix('<')
        .and_then(|rest| rest.split_once('>'))
        .map_or_else(
            || target.split_whitespace().next().unwrap_or(""),
            |(url, _)| url,
        );
    if !is_web_url(url) {
        return None;
    }
    Some(WebImage {
        alt: &line[alt_start..alt_end],
        target,
        url,
        end: i + 1,
    })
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

fn parse_pipe_row(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut raw_cells = Vec::new();
    let mut current = String::new();
    let mut chars = trimmed.chars().peekable();
    let mut saw_pipe = false;
    let mut in_backtick = false;
    let mut ended_with_unescaped_pipe = false;

    while let Some(ch) = chars.next() {
        if ch == '`' {
            in_backtick = !in_backtick;
            current.push(ch);
            ended_with_unescaped_pipe = false;
            continue;
        }
        if !in_backtick && ch == '\\' {
            if chars.peek() == Some(&'|') {
                current.push('|');
                chars.next();
                ended_with_unescaped_pipe = false;
                continue;
            }
            if chars.peek() == Some(&'\\') {
                current.push('\\');
                chars.next();
                ended_with_unescaped_pipe = false;
                continue;
            }
        }
        if !in_backtick && ch == '|' {
            saw_pipe = true;
            raw_cells.push(current);
            current = String::new();
            ended_with_unescaped_pipe = true;
            continue;
        }
        current.push(ch);
        ended_with_unescaped_pipe = false;
    }
    if !saw_pipe {
        return None;
    }
    raw_cells.push(current);

    if trimmed.starts_with('|') && !raw_cells.is_empty() {
        raw_cells.remove(0);
    }
    if ended_with_unescaped_pipe && !raw_cells.is_empty() {
        raw_cells.pop();
    }

    if raw_cells.is_empty() {
        return None;
    }
    Some(
        raw_cells
            .into_iter()
            .map(|cell| cell.trim().to_owned())
            .collect(),
    )
}

fn is_gfm_separator_row(line: &str, expected_cols: usize) -> bool {
    let Some(cells) = parse_pipe_row(line) else {
        return false;
    };
    if cells.len() != expected_cols {
        return false;
    }
    cells.iter().all(|cell| {
        if cell.is_empty() {
            return false;
        }
        let s = cell.strip_prefix(':').unwrap_or(cell);
        let s = s.strip_suffix(':').unwrap_or(s);
        !s.is_empty() && s.bytes().all(|b| b == b'-')
    })
}

/// Parsed GitHub-Flavored Markdown pipe table.
pub(crate) struct GfmTable {
    pub(crate) headers: Vec<String>,
    pub(crate) rows: Vec<Vec<String>>,
    pub(crate) raw_markdown: String,
}

fn gfm_table_headers(header: &str, separator: &str) -> Option<Vec<String>> {
    if !separator.contains('|') || !separator.contains('-') {
        return None;
    }
    let headers = parse_pipe_row(header)?;
    if headers.iter().all(|h| h.is_empty()) || !is_gfm_separator_row(separator, headers.len()) {
        return None;
    }
    Some(headers)
}

fn gfm_table_row(line: &str) -> Option<Vec<String>> {
    if Fence::open(line).is_some() {
        return None;
    }
    parse_pipe_row(line)
}

/// Parses a GFM pipe table starting at `lines[start]`, returning the table and the first line
/// index after it. Shared by chat bubble segmentation and plain Markdown block splitting.
pub(crate) fn parse_gfm_table(lines: &[&str], start: usize) -> Option<(GfmTable, usize)> {
    let headers = gfm_table_headers(lines.get(start)?, lines.get(start + 1)?)?;
    let col_count = headers.len();
    let mut rows = Vec::new();
    let mut end = start + 2;
    while let Some(line) = lines.get(end) {
        let Some(mut cells) = gfm_table_row(line) else {
            break;
        };
        cells.truncate(col_count);
        cells.resize(col_count, String::new());
        rows.push(cells);
        end += 1;
    }
    let raw_markdown = lines[start..end].join("\n");
    Some((
        GfmTable {
            headers,
            rows,
            raw_markdown,
        },
        end,
    ))
}

fn split_markdown_callouts(source: &str) -> Vec<MarkdownChunk> {
    let lines: Vec<&str> = source.lines().collect();
    let mut chunks = Vec::new();
    let mut prose_lines: Vec<&str> = Vec::new();
    let mut fences = FenceTracker::default();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if fences.is_fenced(line) {
            prose_lines.push(line);
            i += 1;
            continue;
        }
        // A table touching prose can become a lazy list continuation. Separate
        // both ends so a following numbered item cannot become a table row.
        if line.contains('|')
            && strip_up_to_three_spaces(line).is_some()
            && let Some(separator) = lines.get(i + 1)
            && strip_up_to_three_spaces(separator).is_some()
            && gfm_table_headers(line, separator).is_some()
        {
            if prose_lines.last().is_some_and(|s| !s.trim().is_empty()) {
                prose_lines.push("");
            }
            prose_lines.extend_from_slice(&lines[i..i + 2]);
            i += 2;
            while let Some(row) = lines.get(i)
                && gfm_table_row(row).is_some()
            {
                prose_lines.push(row);
                i += 1;
            }
            if lines.get(i).is_some_and(|s| !s.trim().is_empty()) {
                prose_lines.push("");
            }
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
        if crate::client::cache::context::source_link_id(line).is_some() {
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
            background_color: Some(rush.tonal),
            color: Some(rush.text),
            ..Default::default()
        });

    div()
        .w_full()
        .min_w_0()
        .prose_size(TYPE_BODY)
        .text_color(rush.text)
        .child(
            TextView::markdown(element_id, with_web_images_as_links(source))
                .selectable(true)
                .style(style)
                .inline_code_style(
                    StyleRefinement::default()
                        .bg(rush.tonal)
                        .text_color(rush.text)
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
                })
                .link_tooltip(|href, _, cx| {
                    let href = href.clone();
                    cx.new(|cx| HoverLinkPreview::new(href, cx)).into()
                }),
        )
        .into_any_element()
}

/// Renders a GFM Markdown fragment using RushDino's typography, selectable `TextView`,
/// bespoke GitHub Callout cards, and link interaction rules.
struct HoverLinkPreview {
    url: SharedString,
}

impl HoverLinkPreview {
    fn new(url: SharedString, cx: &mut Context<Self>) -> Self {
        crate::views::links::set_hovered_web_link(url.as_ref(), cx);
        let url_for_drop = url.clone();
        cx.on_release(move |_, cx| {
            crate::views::links::clear_hovered_web_link(url_for_drop.as_ref(), cx);
        })
        .detach();
        Self { url }
    }
}

impl gpui::Render for HoverLinkPreview {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        div()
            .max_w(px(360.0))
            .px_2()
            .py_1()
            .rounded(RADIUS_SM)
            .bg(rush.raised)
            .border_1()
            .border_color(rush.hair)
            .shadow(rush.shadow_lift())
            .truncate()
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .child(self.url.clone())
    }
}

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
                    let tone = match kind {
                        CalloutKind::Note | CalloutKind::Important => TagTone::Accent,
                        CalloutKind::Tip => TagTone::Success,
                        CalloutKind::Warning => TagTone::Attention,
                        CalloutKind::Caution => TagTone::Danger,
                    };
                    let body = (!body.is_empty())
                        .then(|| rush_prose_text_view(chunk_id, body, rush, md_style.clone()));
                    callout(
                        kind.icon(),
                        tone,
                        Some(kind.label().into()),
                        div().w_full().children(body),
                        &rush,
                    )
                    .into_any_element()
                }
            }
        }))
        .into_any_element()
}

/// Renders single-paragraph inline Markdown (bold, italic, inline code, links) for table cells
/// and compact cards with mouse drag text selection.
/// What a line of Markdown reads as once drawn: a link's label, code without its backticks, no
/// emphasis markers. Text that only looks like a list or a heading keeps its first characters.
pub fn inline_text(source: &str) -> String {
    if !source.contains(['*', '`', '[', '_', '~', '<', '\\', '&']) {
        return source.to_owned();
    }
    let options = markdown::ParseOptions {
        constructs: markdown::Constructs {
            block_quote: false,
            code_fenced: false,
            code_indented: false,
            definition: false,
            heading_atx: false,
            heading_setext: false,
            html_flow: false,
            list_item: false,
            thematic_break: false,
            ..markdown::Constructs::gfm()
        },
        ..markdown::ParseOptions::gfm()
    };
    match markdown::to_mdast(source, &options) {
        Ok(tree) => tree.to_string(),
        Err(_) => source.to_owned(),
    }
}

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
            background_color: Some(rush.tonal),
            color: Some(rush.text),
            ..Default::default()
        });
    div()
        .w_full()
        .min_w_0()
        .child(
            TextView::markdown(element_id, web_images_as_links(trimmed).into_owned())
                .selectable(true)
                .style(style)
                .inline_code_style(
                    StyleRefinement::default()
                        .bg(rush.tonal)
                        .text_color(rush.text)
                        .rounded(RADIUS_SM),
                )
                .on_link_click(|href, _, _, cx| {
                    crate::views::links::open_message_link(href.as_ref(), cx);
                })
                .link_tooltip(|href, _, cx| {
                    let href = href.clone();
                    cx.new(|cx| HoverLinkPreview::new(href, cx)).into()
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
                })
                .link_tooltip(|href, _, cx| {
                    let href = href.clone();
                    cx.new(|cx| HoverLinkPreview::new(href, cx)).into()
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: a copied cell keeps its markers or its link's address, or loses characters
    // that only look like Markdown.
    #[test]
    fn inline_text_strips_markdown_markers_and_preserves_literals() {
        for (source, read) in [
            ("**Railway** or `data.db`", "Railway or data.db"),
            ("[the docs](https://example.com/a_b)", "the docs"),
            ("volume_name and a * b", "volume_name and a * b"),
            ("`a|b`, items[0], ~5 min", "a|b, items[0], ~5 min"),
            ("1. _First_", "1. First"),
            ("# 3 `x`", "# 3 x"),
            ("$4.21", "$4.21"),
        ] {
            assert_eq!(inline_text(source), read);
        }
    }

    #[test]
    fn web_images_become_links_with_normalized_hosts_and_keep_local_images() {
        for (url, expected) in [
            ("https://me@cdn.x.com:8443/a.png", "cdn.x.com"),
            ("http://Example.COM", "example.com"),
            ("https://[::1]:8080/a.png", "[::1]"),
        ] {
            assert_eq!(web_host(url), expected, "{url}");
        }

        assert_eq!(
            web_images_as_links("Look at ![chart](https://example.com/a.png) here."),
            "Look at [Image: chart](https://example.com/a.png) here."
        );
        assert_eq!(
            web_images_as_links("![](HTTPS://Me@CDN.example.com:8443/x.png?s=1)"),
            "[Image from cdn.example.com](HTTPS://Me@CDN.example.com:8443/x.png?s=1)"
        );
        assert_eq!(
            web_images_as_links(r#"![a](https://x.com/it's(1).png "Title")!"#),
            r#"[Image: a](https://x.com/it's(1).png "Title")!"#
        );
        assert_eq!(
            web_images_as_links("[![ci](https://img.shields.io/b.svg)](https://example.com/ci)"),
            "[ci](https://example.com/ci)"
        );
        for kept in [
            "![shot](~/Desktop/shot.png) and ![local](file:///tmp/a.png)",
            "Inline `![x](https://a.com/b.png)` code",
            "```md\n![x](https://a.com/b.png)\n```",
            "Escaped \\![x](https://a.com/b.png)",
            "Broken ![x](https://a.com/b.png",
        ] {
            assert!(
                matches!(web_images_as_links(kept), std::borrow::Cow::Borrowed(_)),
                "{kept:?} should stay as written"
            );
        }
    }

    #[test]
    fn gfm_tables_split_blocks_while_preserving_fences_and_malformed_headers() {
        let md = "1. Ba góc nhìn độc lập\n| Góc nhìn | Nhận xét |\n|---|---|\n| Nội dung | Tốt |\n2. Cảm giác thiếu xuất hiện ở đâu?\n- 0–2s: Mở đầu tốt";
        let chunks = split_markdown_callouts(md);
        let [MarkdownChunk::Prose(text)] = chunks.as_slice() else {
            panic!("Expected one selectable block");
        };
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        use markdown::mdast::Node;
        assert!(matches!(tree.children().unwrap().as_slice(), [
            Node::List(_), Node::Table(table), Node::List(next), ..
        ] if table.children.len() == 2 && next.start == Some(2)));
        assert_eq!(split_markdown_callouts(text), chunks);

        for kept in [
            "Intro\n~~~md\n| A | B |\n|---|---|\n| x | y |\n~~~",
            "```\nIntro\n| A | B |\n|---|---|\n| x | y |\n```",
            "Intro\n| A | B |\n|---|---|---|\n| x | y |",
            "Intro\n| A | B |\n|---|no|\n| x | y |",
            "Intro\n\nA | B\n:---|---:\nx | y\n\nEnd",
        ] {
            assert_eq!(
                split_markdown_callouts(kept),
                [MarkdownChunk::Prose(kept.to_owned())]
            );
        }
        assert_eq!(
            split_markdown_callouts("Intro\nA | B\n:---|---:\nx | y"),
            [MarkdownChunk::Prose(
                "Intro\n\nA | B\n:---|---:\nx | y".to_owned()
            )]
        );
    }

    #[test]
    fn split_markdown_callouts_preserves_prose_and_ignores_fenced_markers() {
        let prose = "Đoạn **một** tiếng Việt.\n\n## Tiêu đề\n\n- Mục 1\n- Mục 2\n\nĐoạn cuối với `code_xanh`.";
        assert_eq!(
            split_markdown_callouts(prose),
            vec![MarkdownChunk::Prose(prose.to_owned())]
        );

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
        assert_eq!(
            split_markdown_callouts(md),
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
    fn strip_unopenable_links_drops_dead_targets_and_keeps_openable_ones() {
        let hex = "a".repeat(64);
        let openable = format!(
            "[Web](https://example.com) \
             [Space](rushdino://space/s1/a.md) \
             [Source](rushdino://source/{hex}) \
             [Local](file:///Users/alice/clip.mp4)"
        );
        let code = "`[Code](file:///etc/passwd)`\n```\n[Fence](file:///etc/passwd)\n```";
        let md =
            format!("{openable} [System](file:///etc/passwd) [Js](javascript:alert(1)) {code}");

        assert_eq!(
            strip_unopenable_links(&md),
            format!("{openable} System Js {code}")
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
