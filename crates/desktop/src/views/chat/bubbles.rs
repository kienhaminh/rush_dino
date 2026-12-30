use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, StyledImage as _, Window, div, img, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{
    Icon, IconName,
    clipboard::Clipboard,
    h_flex,
    text::{TextView, TextViewStyle},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use rushdino_widgets::markdown::Fence;

use crate::client::context_sources::source_link_id;
use crate::content_render::markdown::{gfm_table_headers, inline_text, parse_pipe_row};
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::UiWidgetData;
use crate::models::spaces::{MessageLink, message_link};
use crate::theme::TypeScale as _;
use crate::theme::menu::{ContextMenu as _, Menu, MenuItem};
use crate::theme::{
    ICON_LG, ICON_SM, RADIUS_LG, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, TableCells,
    data_table, table_columns, table_text,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MessageBubble {
    Prose(String),
    DataTable {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        raw_markdown: String,
    },
    DataBlock {
        format: String,
        raw: String,
    },
    CodeBlock {
        language: Option<String>,
        code: String,
    },
    Diagram {
        language: String,
        source: String,
    },
    UiCard {
        source: String,
        closed: bool,
    },
    Image {
        source: String,
        alt: Option<String>,
    },
    LinkAttachment {
        items: Vec<(String, String)>,
    },
}

/// Segments an assistant Markdown reply into dedicated typed bubbles while keeping
/// prose paragraphs and inline formatting intact.
pub(crate) fn segment_message_bubbles(markdown: &str) -> Vec<MessageBubble> {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        while i < lines.len() && lines[i].trim().is_empty() {
            i += 1;
        }
        if i >= lines.len() {
            break;
        }

        if let Some((fence, info)) = Fence::open(lines[i]) {
            let body_start = i + 1;
            let mut body_end = body_start;
            let mut closed = false;
            while body_end < lines.len() {
                if fence.closes(lines[body_end]) {
                    closed = true;
                    break;
                }
                body_end += 1;
            }
            let raw_body = lines[body_start..body_end].join("\n");
            let lang = info.split_whitespace().next().unwrap_or("").trim();
            let lang_lower = lang.to_ascii_lowercase();
            if is_diagram_format(&lang_lower) {
                out.push(MessageBubble::Diagram {
                    language: lang_lower,
                    source: raw_body,
                });
            } else if is_ui_format(&lang_lower) {
                out.push(MessageBubble::UiCard {
                    source: raw_body,
                    closed,
                });
            } else if is_data_format(&lang_lower) {
                out.push(MessageBubble::DataBlock {
                    format: lang_lower,
                    raw: raw_body,
                });
            } else {
                out.push(MessageBubble::CodeBlock {
                    language: (!lang.is_empty()).then(|| lang.to_owned()),
                    code: raw_body,
                });
            }
            i = if closed { body_end + 1 } else { lines.len() };
            continue;
        }

        if let Some((table, next_i)) = try_parse_gfm_table(&lines, i) {
            out.push(table);
            i = next_i;
            continue;
        }

        if let Some((alt, source)) = parse_standalone_image(lines[i]) {
            out.push(MessageBubble::Image { source, alt });
            i += 1;
            continue;
        }

        let attachment = is_file_link_line(lines[i]);
        let block_start = i;
        let mut block_end = i + 1;
        while block_end < lines.len()
            && !lines[block_end].trim().is_empty()
            && Fence::open(lines[block_end]).is_none()
            && try_parse_gfm_table(&lines, block_end).is_none()
            && parse_standalone_image(lines[block_end]).is_none()
            && is_file_link_line(lines[block_end]) == attachment
        {
            block_end += 1;
        }

        let block = &lines[block_start..block_end];
        let joined = block.join("\n");
        let trimmed = joined.trim();

        if is_standalone_json_block(trimmed) {
            out.push(MessageBubble::DataBlock {
                format: "json".to_owned(),
                raw: trimmed.to_owned(),
            });
            i = block_end;
            continue;
        }

        if let Some(items) = parse_link_attachment_block(block) {
            // Links on lines of their own with blank lines between them are one list.
            if let Some(MessageBubble::LinkAttachment { items: list }) = out.last_mut() {
                list.extend(items);
            } else {
                out.push(MessageBubble::LinkAttachment { items });
            }
            i = block_end;
            continue;
        }

        push_prose(&mut out, &joined);
        i = block_end;
    }

    if markdown.contains("rushdino://space/") {
        append_inline_artifacts(&mut out);
    }
    out
}

// Keep the sentence and its inline link. Add one preview below the reply even if
// the bot mentions the same document several times or also attaches it.
fn append_inline_artifacts(parts: &mut Vec<MessageBubble>) {
    use markdown::mdast::Node;
    fn collect(node: &Node, links: &mut Vec<(String, String)>) {
        if let Node::Link(link) = node
            && super::artifact_card::artifact_link(&link.url)
        {
            links.push((node.to_string(), link.url.clone()));
        } else if let Node::Image(image) = node
            && super::artifact_card::artifact_link(&image.url)
        {
            links.push((image.alt.clone(), image.url.clone()));
        } else if let Some(children) = node.children() {
            for child in children {
                collect(child, links);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut links = Vec::new();
    for part in parts.iter() {
        match part {
            MessageBubble::LinkAttachment { items } => {
                seen.extend(items.iter().map(|(_, url)| url.clone()))
            }
            MessageBubble::Prose(text) if text.contains("rushdino://space/") => {
                if let Ok(tree) = markdown::to_mdast(text, &markdown::ParseOptions::default()) {
                    collect(&tree, &mut links);
                }
            }
            _ => {}
        }
    }
    links.retain(|(_, url)| seen.insert(url.clone()));
    if !links.is_empty() {
        parts.push(MessageBubble::LinkAttachment { items: links });
    }
}

fn push_prose(out: &mut Vec<MessageBubble>, chunk: &str) {
    let trimmed = chunk.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(MessageBubble::Prose(prev)) = out.last_mut() {
        prev.push_str("\n\n");
        prev.push_str(trimmed);
    } else {
        out.push(MessageBubble::Prose(trimmed.to_owned()));
    }
}

fn is_data_format(lang_lower: &str) -> bool {
    matches!(lang_lower, "json" | "csv" | "tsv" | "yaml" | "yml" | "toml")
}

fn is_diagram_format(lang_lower: &str) -> bool {
    matches!(lang_lower, "mermaid" | "diagram" | "rd-diagram")
}

fn is_ui_format(lang_lower: &str) -> bool {
    matches!(lang_lower, "ui" | "rushui")
}

fn try_parse_gfm_table(lines: &[&str], start: usize) -> Option<(MessageBubble, usize)> {
    let headers = gfm_table_headers(lines[start], lines.get(start + 1)?)?;
    let col_count = headers.len();
    let mut rows = Vec::new();
    let mut end = start + 2;
    while end < lines.len() {
        let line = lines[end];
        if line.trim().is_empty() || Fence::open(line).is_some() {
            break;
        }
        let Some(mut cells) = parse_pipe_row(line) else {
            break;
        };
        cells.truncate(col_count);
        cells.resize(col_count, String::new());
        rows.push(cells);
        end += 1;
    }

    let raw_markdown = lines[start..end].join("\n");
    Some((
        MessageBubble::DataTable {
            headers,
            rows,
            raw_markdown,
        },
        end,
    ))
}

fn split_markdown_bracket_pair(rest: &str) -> Option<(&str, &str)> {
    if !rest.starts_with('[') || !rest.ends_with(')') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut i = 1;
    let mut bracket_depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'[' => bracket_depth += 1,
            b']' => {
                bracket_depth -= 1;
                if bracket_depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if bracket_depth != 0 || i + 1 >= bytes.len() || bytes[i + 1] != b'(' {
        return None;
    }

    let label = &rest[1..i];
    let target = &rest[i + 2..rest.len() - 1];
    if !has_balanced_parens(target) {
        return None;
    }
    Some((label, target))
}

fn has_balanced_parens(s: &str) -> bool {
    let mut depth = 0i32;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

// Standalone attachment rows bypass the Markdown renderer.
fn attachment_label(raw: &str) -> String {
    let mut chars = raw.chars().peekable();
    let mut label = String::with_capacity(raw.len());
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(next) = chars.next_if(char::is_ascii_punctuation)
        {
            label.push(next);
            continue;
        }
        label.push(c);
    }
    label
}

fn parse_standalone_image(line: &str) -> Option<(Option<String>, String)> {
    let trimmed = line.trim();
    let after_bang = trimmed.strip_prefix('!')?;
    let (alt_raw, target_raw) = split_markdown_bracket_pair(after_bang)?;

    let target = extract_image_target(target_raw)?;
    if !is_supported_image_target(&target) {
        return None;
    }

    let alt_trimmed = alt_raw.trim();
    let alt = (!alt_trimmed.is_empty()).then(|| attachment_label(alt_trimmed));
    Some((alt, target))
}

fn extract_image_target(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(inner) = trimmed.strip_prefix('<') {
        let end = inner.find('>')?;
        let path = inner[..end].trim();
        let trailing = inner[end + 1..].trim();
        if path.is_empty() || (!trailing.is_empty() && !is_quoted_title(trailing)) {
            return None;
        }
        return Some(path.to_owned());
    }
    if let Some((first, rest)) = trimmed.split_once(char::is_whitespace) {
        let trailing = rest.trim();
        if !trailing.is_empty() && !is_quoted_title(trailing) {
            return None;
        }
        return (!first.is_empty()).then(|| first.to_owned());
    }
    Some(trimmed.to_owned())
}

fn is_quoted_title(s: &str) -> bool {
    (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
}

fn is_supported_image_target(target: &str) -> bool {
    if target.starts_with("rushdino://") {
        return source_link_id(target).is_some();
    }
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return true;
    }
    let path_only = lower.split(['?', '#']).next().unwrap_or(&lower);
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg"]
        .iter()
        .any(|ext| path_only.ends_with(ext))
}

fn parse_standalone_link(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    let rest = trimmed
        .strip_prefix("- ")
        .map(str::trim_start)
        .unwrap_or(trimmed);
    if let Some(image) = rest.strip_prefix('!') {
        let (label, target) = split_markdown_bracket_pair(image)?;
        let url = extract_image_target(target)?;
        return super::artifact_card::artifact_link(&url).then(|| (attachment_label(label), url));
    }
    let (label_raw, url_raw) = split_markdown_bracket_pair(rest)?;
    let label = label_raw.trim();
    let url = url_raw.trim();
    if label.is_empty()
        || label.starts_with("![")
        || url.is_empty()
        || url.chars().any(char::is_whitespace)
    {
        return None;
    }
    Some((attachment_label(label), url.to_owned()))
}

// A file may follow the bot's caption with just a newline.
pub(super) fn attachments_only(markdown: &str) -> bool {
    let text = markdown.trim();
    !text.is_empty()
        && text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .all(|line| is_file_link_line(line) || parse_standalone_image(line).is_some())
}

pub(super) fn preload_reply(id: &str, markdown: &str, window: &Window, cx: &mut App) {
    for (ix, part) in segment_message_bubbles(markdown).into_iter().enumerate() {
        match part {
            MessageBubble::Image { source, .. } => {
                if let Some(source) = source_link_id(&source) {
                    crate::views::links::ensure_source_image_preview(source, cx);
                    return;
                }
            }
            MessageBubble::LinkAttachment { items } => {
                for (link, (name, url)) in items.into_iter().enumerate() {
                    let key = SharedString::from(format!("md-{id}-seg-{ix}-link-{link}"));
                    if let Some(media) = crate::views::file_page::InlineMedia::new(key, &name, &url)
                    {
                        media.preload(window, cx);
                        return;
                    }
                }
            }
            _ => {}
        }
    }
}

fn is_file_link_line(line: &str) -> bool {
    line.contains("](rushdino://")
        && parse_standalone_link(line).is_some_and(|(_, url)| {
            source_link_id(&url).is_some()
                || matches!(message_link(&url), MessageLink::SpaceFile { .. })
        })
}

fn parse_link_attachment_block(lines: &[&str]) -> Option<Vec<(String, String)>> {
    let mut items = Vec::with_capacity(lines.len());
    for line in lines {
        items.push(parse_standalone_link(line)?);
    }
    (!items.is_empty()).then_some(items)
}

fn is_standalone_json_block(trimmed: &str) -> bool {
    let looks_like_json = (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'));
    if !looks_like_json {
        return false;
    }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::Object(_)) => true,
        Ok(serde_json::Value::Array(items)) => {
            items.len() >= 2
                || items.iter().any(|item| {
                    matches!(
                        item,
                        serde_json::Value::Object(_) | serde_json::Value::Array(_)
                    )
                })
        }
        _ => false,
    }
}

/// Renders pre-segmented bubbles without re-parsing the message markdown on every frame.
pub(crate) fn render_presegmented_message_bubbles(
    element_id: SharedString,
    copy_prefix: SharedString,
    bubbles: &[MessageBubble],
    rush: RushTheme,
    md_style: TextViewStyle,
    on_send: Option<ActionHandler>,
) -> AnyElement {
    if bubbles.is_empty() {
        return div().into_any_element();
    }
    if bubbles.len() == 1
        && let Some(MessageBubble::Prose(text)) = bubbles.first()
    {
        return render_prose_bubble(
            element_id,
            copy_prefix,
            SharedString::from(text.clone()),
            rush,
            md_style,
        );
    }

    v_flex()
        .w_full()
        .items_start()
        .gap_3()
        .children(bubbles.iter().enumerate().map(|(ix, bubble)| {
            let bubble_id = SharedString::from(format!("{element_id}-seg-{ix}"));
            let bubble_copy = SharedString::from(format!("{copy_prefix}-seg-{ix}"));
            let rendered = render_single_bubble(
                bubble_id,
                bubble_copy,
                bubble.clone(),
                rush,
                md_style.clone(),
                on_send.clone(),
            );
            if ix > 0
                && matches!(bubble, MessageBubble::Prose(text) if prose_starts_with_heading(text))
            {
                div()
                    .w_full()
                    .min_w_0()
                    .pt_1p5()
                    .child(rendered)
                    .into_any_element()
            } else {
                rendered
            }
        }))
        .into_any_element()
}

/// True when a prose segment starts with an ATX Markdown heading (`#`..`######` + space).
fn prose_starts_with_heading(text: &str) -> bool {
    let trimmed = text.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ')
}

/// `on_send` is what a ```` ```ui ```` fence's send buttons do; without one they copy.
pub(crate) fn render_segmented_message_bubbles(
    element_id: SharedString,
    copy_prefix: SharedString,
    markdown: SharedString,
    rush: RushTheme,
    md_style: TextViewStyle,
    on_send: Option<ActionHandler>,
) -> AnyElement {
    let bubbles = segment_message_bubbles(markdown.as_ref());
    render_presegmented_message_bubbles(element_id, copy_prefix, &bubbles, rush, md_style, on_send)
}

fn render_single_bubble(
    element_id: SharedString,
    copy_prefix: SharedString,
    bubble: MessageBubble,
    rush: RushTheme,
    md_style: TextViewStyle,
    on_send: Option<ActionHandler>,
) -> AnyElement {
    match bubble {
        MessageBubble::Prose(text) => render_prose_bubble(
            element_id,
            copy_prefix,
            SharedString::from(text),
            rush,
            md_style,
        ),
        MessageBubble::DataTable {
            headers,
            rows,
            raw_markdown,
        } => render_data_table_bubble(element_id, headers, rows, raw_markdown, rush, md_style),
        MessageBubble::DataBlock { format, raw } => {
            render_data_block_bubble(element_id, format, raw, rush)
        }
        MessageBubble::CodeBlock { language, code } => {
            render_code_block_bubble(element_id, copy_prefix, language, code, rush, md_style)
        }
        MessageBubble::Diagram { source, .. } => {
            crate::content_render::mermaid::render_mermaid_card(element_id, source, rush)
        }
        MessageBubble::UiCard { source, closed } => InlineUiBubble {
            element_id,
            copy_prefix,
            source,
            closed,
            rush,
            md_style,
            on_send,
        }
        .into_any_element(),
        MessageBubble::Image { source, alt } => render_image_bubble(element_id, source, alt, rush),
        MessageBubble::LinkAttachment { items } => {
            render_link_attachment_bubble(element_id, items, rush)
        }
    }
}

type BubbleMenuBuilder = Rc<dyn Fn(Menu, &mut Window, &mut App) -> Menu>;

/// One message part's own actions (a table's CSV, a code block's file). Right-clicking the part
/// opens them; the message's More menu lists them under `label`. No part shows a button of its
/// own: like a Slack message, a reply has one toolbar.
#[derive(Clone)]
pub(crate) struct PartActions {
    pub(crate) label: String,
    pub(crate) build: BubbleMenuBuilder,
}

impl PartActions {
    fn new(
        label: impl Into<String>,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            build: Rc::new(build),
        }
    }
}

/// The actions of a part that has some of its own.
pub(crate) fn part_actions(bubble: &MessageBubble) -> Option<PartActions> {
    match bubble {
        MessageBubble::DataTable {
            headers,
            rows,
            raw_markdown,
        } => Some(table_actions(headers, rows, raw_markdown.clone())),
        MessageBubble::DataBlock { format, raw } => Some(data_actions(format, raw)),
        MessageBubble::CodeBlock { language, code } => {
            Some(code_actions(language.as_deref(), code))
        }
        MessageBubble::Image { source, .. } => Some(image_actions(source)),
        MessageBubble::Prose(_)
        | MessageBubble::Diagram { .. }
        | MessageBubble::UiCard { .. }
        | MessageBubble::LinkAttachment { .. } => None,
    }
}

/// What a message's More button and a right-click on it open: copy the whole message, then one
/// submenu per part with actions of its own ("Table", or "Table 1" and "Table 2" when there are
/// two).
pub(crate) fn message_menu(
    copy_text: Option<String>,
    parts: Vec<PartActions>,
) -> Option<BubbleMenuBuilder> {
    if copy_text.is_none() && parts.is_empty() {
        return None;
    }
    let mut parts = parts;
    number_repeated_labels(&mut parts);
    Some(Rc::new(move |menu, window, cx| {
        let mut menu = menu.min_w(px(200.0));
        if let Some(text) = copy_text.clone() {
            menu = menu.item(MenuItem::new("Copy Message").on_click(move |_, _, cx| {
                copy_to_clipboard(text.clone(), cx);
            }));
        }
        menu = menu.separator();
        for part in &parts {
            let actions = Menu::default().min_w(px(176.0));
            menu = menu.submenu(part.label.clone(), (part.build)(actions, window, cx));
        }
        menu
    }))
}

/// "Table" stays "Table" alone, and becomes "Table 1" and "Table 2" when there are two.
fn number_repeated_labels(parts: &mut [PartActions]) {
    let labels: Vec<String> = parts.iter().map(|p| p.label.clone()).collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for part in parts {
        if labels.iter().filter(|l| **l == part.label).count() > 1 {
            let n = seen.entry(part.label.clone()).or_default();
            *n += 1;
            part.label = format!("{} {n}", part.label);
        }
    }
}

/// A part whose actions open on right-click.
fn with_part_menu(
    id: SharedString,
    full_width: bool,
    content: AnyElement,
    actions: PartActions,
) -> AnyElement {
    let build = actions.build;
    div()
        .id(id)
        .when(full_width, |d| d.w_full())
        .min_w_0()
        .max_w_full()
        .child(content)
        .context_menu(move |menu, window, cx| build(menu.min_w(px(176.0)), window, cx))
        .into_any_element()
}

fn table_actions(headers: &[String], rows: &[Vec<String>], raw_markdown: String) -> PartActions {
    let csv = table_to_csv(headers, rows);
    let tsv = table_text(headers, rows);
    let json = table_to_json(headers, rows);
    PartActions::new("Table", move |menu, _, _| {
        let raw_markdown = raw_markdown.clone();
        let csv_copy = csv.clone();
        let csv_save = csv.clone();
        let tsv = tsv.clone();
        let json = json.clone();
        menu.item(MenuItem::new("Copy as Markdown").on_click(move |_, _, cx| {
            copy_to_clipboard(raw_markdown.clone(), cx);
        }))
        .item(MenuItem::new("Copy as CSV").on_click(move |_, _, cx| {
            copy_to_clipboard(csv_copy.clone(), cx);
        }))
        .item(MenuItem::new("Copy as TSV").on_click(move |_, _, cx| {
            copy_to_clipboard(tsv.clone(), cx);
        }))
        .item(MenuItem::new("Copy as JSON").on_click(move |_, _, cx| {
            copy_to_clipboard(json.clone(), cx);
        }))
        .separator()
        .item(MenuItem::new("Save as CSV…").on_click(move |_, _, cx| {
            save_text_to_file("table.csv".to_owned(), csv_save.clone(), cx);
        }))
    })
}

fn data_actions(format: &str, raw: &str) -> PartActions {
    let (pretty_json, compact_json) = if format == "json" {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
            let trimmed = raw.trim();
            let pretty = serde_json::to_string_pretty(&value)
                .ok()
                .filter(|s| s != trimmed);
            let compact = serde_json::to_string(&value).ok().filter(|s| s != trimmed);
            (pretty, compact)
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    let raw = raw.to_owned();
    let fence = fence_for_code(&raw);
    let fenced = format!("{fence}{format}\n{raw}\n{fence}");
    let default_name = format!("data.{}", data_file_extension(format));
    PartActions::new(format.to_uppercase(), move |menu, _, _| {
        let raw_copy = raw.clone();
        let raw_save = raw.clone();
        let fenced = fenced.clone();
        let default_name = default_name.clone();
        let mut menu = menu.item(MenuItem::new("Copy").on_click(move |_, _, cx| {
            copy_to_clipboard(raw_copy.clone(), cx);
        }));
        if let Some(pretty) = pretty_json.clone() {
            menu = menu.item(
                MenuItem::new("Copy Formatted JSON").on_click(move |_, _, cx| {
                    copy_to_clipboard(pretty.clone(), cx);
                }),
            );
        }
        if let Some(compact) = compact_json.clone() {
            menu = menu.item(
                MenuItem::new("Copy Minified JSON").on_click(move |_, _, cx| {
                    copy_to_clipboard(compact.clone(), cx);
                }),
            );
        }
        menu.item(MenuItem::new("Copy as Markdown").on_click(move |_, _, cx| {
            copy_to_clipboard(fenced.clone(), cx);
        }))
        .separator()
        .item(MenuItem::new("Save as File…").on_click(move |_, _, cx| {
            save_text_to_file(default_name.clone(), raw_save.clone(), cx);
        }))
    })
}

fn code_actions(language: Option<&str>, code: &str) -> PartActions {
    let code = code.to_owned();
    let fence = fence_for_code(&code);
    let fenced = format!("{fence}{}\n{code}\n{fence}", language.unwrap_or(""));
    let default_name = format!("snippet.{}", code_file_extension(language));
    PartActions::new("Code", move |menu, _, _| {
        let code_copy = code.clone();
        let code_save = code.clone();
        let fenced = fenced.clone();
        let default_name = default_name.clone();
        menu.item(MenuItem::new("Copy Code").on_click(move |_, _, cx| {
            copy_to_clipboard(code_copy.clone(), cx);
        }))
        .item(MenuItem::new("Copy as Markdown").on_click(move |_, _, cx| {
            copy_to_clipboard(fenced.clone(), cx);
        }))
        .separator()
        .item(MenuItem::new("Save as File…").on_click(move |_, _, cx| {
            save_text_to_file(default_name.clone(), code_save.clone(), cx);
        }))
    })
}

fn image_actions(source: &str) -> PartActions {
    let openable = is_openable_message_link(source);
    let link = source.to_owned();
    PartActions::new("Image", move |menu, _, cx| {
        let link_copy = link.clone();
        let link_open = link.clone();
        if openable {
            if crate::views::links::is_web_url(&link_open) {
                crate::views::links::web_link_context_menu(menu, link_open, cx)
            } else {
                menu.item(MenuItem::new("Open Link").on_click(move |_, _, cx| {
                    crate::views::links::open_message_link(&link_open, cx);
                }))
                .item(MenuItem::new("Copy Link").on_click(move |_, _, cx| {
                    copy_to_clipboard(link_copy.clone(), cx);
                }))
            }
        } else {
            menu.item(MenuItem::new("Copy Path").on_click(move |_, _, cx| {
                copy_to_clipboard(link_copy.clone(), cx);
            }))
        }
    })
}

/// A widget's actions for its message's More menu: its code, shown or copied. Reset stays on the
/// widget's own right-click menu, next to the view it resets.
pub(crate) fn widget_actions(
    widget: &UiWidgetData,
    show_code: bool,
    view: gpui::Entity<crate::views::chat::view::ChatView>,
) -> PartActions {
    let code = widget_code_text(&widget.spec);
    let widget_id = widget.id.clone();
    let label = if widget.title.trim().is_empty() {
        "Widget".to_owned()
    } else {
        widget.title.trim().to_owned()
    };
    PartActions::new(label, move |menu, _, _| {
        let view = view.clone();
        let widget_id = widget_id.clone();
        let code = code.clone();
        menu.item(
            MenuItem::new(if show_code { "Show View" } else { "View Code" }).on_click(
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_widget_code(widget_id.clone(), cx)
                    });
                },
            ),
        )
        .item(MenuItem::new("Copy Code").on_click(move |_, _, cx| {
            copy_to_clipboard(code.clone(), cx);
        }))
    })
}

fn widget_code_text(spec: &serde_json::Value) -> String {
    serde_yaml::to_string(spec)
        .ok()
        .unwrap_or_else(|| serde_json::to_string_pretty(spec).unwrap_or_else(|_| spec.to_string()))
}

fn copy_to_clipboard(text: String, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

fn save_text_to_file(default_name: String, content: String, cx: &mut App) {
    let dir = dirs::download_dir()
        .or_else(dirs::document_dir)
        .unwrap_or_else(std::env::temp_dir);
    let choice = cx.prompt_for_new_path(&dir, Some(&default_name));
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(path))) = choice.await {
            let _ = cx
                .background_executor()
                .spawn(async move { std::fs::write(path, content.as_bytes()) })
                .await;
        }
    })
    .detach();
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn table_to_csv(headers: &[String], rows: &[Vec<String>]) -> String {
    let col_count = headers.len();
    let mut lines = Vec::with_capacity(rows.len() + 1);
    lines.push(
        headers
            .iter()
            .map(|h| csv_escape(h))
            .collect::<Vec<_>>()
            .join(","),
    );
    for row in rows {
        let cells: Vec<String> = (0..col_count)
            .map(|ix| csv_escape(row.get(ix).map(String::as_str).unwrap_or("")))
            .collect();
        lines.push(cells.join(","));
    }
    lines.join("\n")
}

fn table_to_json(headers: &[String], rows: &[Vec<String>]) -> String {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let keys: Vec<String> = headers
        .iter()
        .enumerate()
        .map(|(ix, header)| {
            let base = if header.trim().is_empty() {
                format!("col_{}", ix + 1)
            } else {
                header.clone()
            };
            let count = seen.entry(base.clone()).or_insert(0);
            *count += 1;
            if *count == 1 {
                base
            } else {
                format!("{base}_{}", *count)
            }
        })
        .collect();
    let records: Vec<serde_json::Map<String, serde_json::Value>> = rows
        .iter()
        .map(|row| {
            let mut obj = serde_json::Map::new();
            for (ix, key) in keys.iter().enumerate() {
                let value = row.get(ix).map(String::as_str).unwrap_or("");
                obj.insert(key.clone(), serde_json::Value::String(value.to_owned()));
            }
            obj
        })
        .collect();
    serde_json::to_string_pretty(&records).unwrap_or_else(|_| "[]".to_owned())
}

fn code_file_extension(language: Option<&str>) -> &'static str {
    match language
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("rust" | "rs") => "rs",
        Some("python" | "py") => "py",
        Some("javascript" | "js") => "js",
        Some("typescript" | "ts") => "ts",
        Some("tsx") => "tsx",
        Some("jsx") => "jsx",
        Some("bash" | "sh" | "zsh") => "sh",
        Some("sql") => "sql",
        Some("html") => "html",
        Some("css") => "css",
        Some("go") => "go",
        Some("java") => "java",
        Some("markdown" | "md") => "md",
        _ => "txt",
    }
}

fn data_file_extension(format: &str) -> &'static str {
    match format {
        "json" => "json",
        "csv" => "csv",
        "tsv" => "tsv",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        _ => "txt",
    }
}

fn render_prose_bubble(
    element_id: SharedString,
    _copy_prefix: SharedString,
    markdown: SharedString,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    crate::content_render::markdown::render_markdown(element_id, markdown.as_ref(), rush, md_style)
}

fn render_data_table_bubble(
    element_id: SharedString,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    raw_markdown: String,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    let card_id = SharedString::from(format!("{element_id}-card"));
    let scroll_id = SharedString::from(format!("{element_id}-table-scroll"));
    let actions = table_actions(&headers, &rows, raw_markdown);
    let columns = table_columns(&headers, &rows);
    let table = Rc::new((headers, rows));
    let menu = actions.build.clone();
    let cells = move |prefix: &str| -> TableCells {
        let cell = |id: String, value: &str| -> AnyElement {
            if value.contains(['*', '`', '[', '_', '~', '<']) {
                render_table_cell_content(SharedString::from(id), value, rush, md_style.clone())
            } else {
                div().child(value.to_owned()).into_any_element()
            }
        };
        let (headers, rows) = &*table;
        // A heading reads in the table's own small type, whatever its bot marked it up with.
        let header = headers
            .iter()
            .map(|value| div().child(inline_text(value)).into_any_element())
            .collect();
        let count = rows.iter().map(Vec::len).fold(headers.len(), usize::max);
        let body = rows
            .iter()
            .enumerate()
            .map(|(row_ix, row)| {
                (0..count)
                    .map(|ix| {
                        let value = row.get(ix).map(String::as_str).unwrap_or("");
                        cell(format!("{prefix}-td-{row_ix}-{ix}"), value)
                    })
                    .collect()
            })
            .collect();
        (header, body)
    };
    let (header, body) = cells(&element_id);
    let card = data_table(scroll_id, &columns, header, body, &rush)
        .viewable(move || cells("whole-table"))
        .menu(move |m, window, cx| menu(m, window, cx))
        .into_any_element();

    with_part_menu(card_id, true, card, actions)
}

fn render_table_cell_content(
    cell_id: SharedString,
    value: &str,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    crate::content_render::markdown::render_inline_markdown(cell_id, value, rush, md_style)
}

fn render_data_block_bubble(
    element_id: SharedString,
    format: String,
    raw: String,
    rush: RushTheme,
) -> AnyElement {
    let card_id = SharedString::from(format!("{element_id}-card"));
    let actions = data_actions(&format, &raw);
    let card = crate::content_render::data::render_data_card(element_id, format, raw, rush);
    with_part_menu(card_id, false, card, actions)
}

fn is_plain_or_tree_language(language: Option<&str>) -> bool {
    match language.map(str::trim).filter(|s| !s.is_empty()) {
        None => true,
        Some(lang) => matches!(
            lang.to_ascii_lowercase().as_str(),
            "text" | "txt" | "plain" | "plaintext" | "ascii" | "tree" | "org" | "orgchart"
        ),
    }
}

/// A fenced code block's card, without the hover menu.
fn code_card(
    element_id: SharedString,
    fenced: String,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    let mut code_style = StyleRefinement::default()
        .bg(gpui::transparent_black())
        .border_0()
        .rounded_none()
        .px_3()
        .py_2p5()
        .font_family(MONO_FONT_FAMILY)
        .type_size(TYPE_MICRO);
    code_style.overflow.x = Some(gpui::Overflow::Scroll);
    code_style.restrict_scroll_to_axis = Some(true);
    let code_md_style = md_style.code_block(code_style);

    div()
        .w_full()
        .rounded(RADIUS_LG)
        .bg(rush.inset())
        .overflow_hidden()
        .child(
            TextView::markdown(element_id, fenced)
                .selectable(true)
                .style(code_md_style)
                .code_block_actions(|_, _, _| div()),
        )
        .into_any_element()
}

fn render_code_block_bubble(
    element_id: SharedString,
    copy_prefix: SharedString,
    language: Option<String>,
    code: String,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    if is_plain_or_tree_language(language.as_deref())
        && let Some(parsed) = crate::content_render::tree::try_parse_ascii_tree(&code)
    {
        return crate::content_render::tree::render_tree_card(
            element_id,
            copy_prefix,
            parsed,
            code,
            rush,
        );
    }

    let card_id = SharedString::from(format!("{element_id}-card"));
    let actions = code_actions(language.as_deref(), &code);
    let fence = fence_for_code(&code);
    let lang_tag = language.as_deref().unwrap_or("");
    let fenced = format!("{fence}{lang_tag}\n{code}\n{fence}");
    let card = code_card(element_id, fenced, rush, md_style);
    with_part_menu(card_id, false, card, actions)
}

fn fence_for_code(code: &str) -> String {
    let mut max_run = 2usize;
    let mut current = 0usize;
    for ch in code.chars() {
        if ch == '`' {
            current += 1;
            max_run = max_run.max(current);
        } else {
            current = 0;
        }
    }
    "`".repeat(max_run + 1)
}

enum ResolvedImageTarget {
    Local(PathBuf),
    Remote(String),
}

fn resolve_image_target(source: &str) -> ResolvedImageTarget {
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return ResolvedImageTarget::Remote(source.to_owned());
    }
    if let Some(rest) = source.strip_prefix("file://") {
        let stripped = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded =
            crate::models::spaces::percent_decode(stripped).unwrap_or_else(|| stripped.to_owned());
        return ResolvedImageTarget::Local(PathBuf::from(decoded));
    }
    if let Some(rest) = source.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return ResolvedImageTarget::Local(home.join(rest));
    }
    ResolvedImageTarget::Local(PathBuf::from(source))
}

fn is_openable_message_link(href: &str) -> bool {
    source_link_id(href).is_some() || !matches!(message_link(href), MessageLink::Ignored)
}

fn render_image_bubble(
    element_id: SharedString,
    source: String,
    alt: Option<String>,
    rush: RushTheme,
) -> AnyElement {
    let actions = image_actions(&source);
    if let Some(id) = source_link_id(&source) {
        let preview = crate::views::links::SourceImagePreview {
            element_id: SharedString::from(format!("{element_id}-preview")),
            source_id: id.to_owned(),
            href: source,
            name: alt.unwrap_or_else(|| "Image".to_owned()),
            rush,
            multi_tile: false,
        };
        return with_part_menu(element_id, false, preview.into_any_element(), actions);
    }
    let show_caption = alt.is_some();
    let fallback_source = source.clone();
    let media = match resolve_image_target(&source) {
        ResolvedImageTarget::Local(path) => img(path)
            .max_w_full()
            .max_h(px(360.0))
            .when(show_caption, |el| el.rounded_t(RADIUS_LG))
            .when(!show_caption, |el| el.rounded(RADIUS_LG))
            .object_fit(ObjectFit::Contain)
            .with_fallback(move || render_image_fallback(&fallback_source, rush))
            .into_any_element(),
        ResolvedImageTarget::Remote(url) => render_web_image_card(&element_id, url, rush),
    };
    let caption_label = alt.unwrap_or(source);
    let card_id = SharedString::from(format!("{element_id}-card"));

    let card = v_flex()
        .rounded(RADIUS_LG)
        .bg(rush.sunken)
        .border_1()
        .border_color(rush.border)
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .flex()
                .justify_center()
                .items_center()
                .child(media),
        )
        .when(show_caption, |bubble| {
            bubble.child(
                div()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .border_t_1()
                    .border_color(rush.hair)
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .truncate()
                    .child(caption_label),
            )
        })
        .into_any_element();

    with_part_menu(card_id, false, card, actions)
}

/// A web image stays a card with its host and an Open in browser button: the app never fetches
/// it, since loading it would tell that host the message was opened (and hand it anything a bot
/// put in the address).
fn render_web_image_card(element_id: &SharedString, url: String, rush: RushTheme) -> AnyElement {
    let host = crate::content_render::markdown::web_host(&url);
    let title = if host.is_empty() {
        "Image from the web".to_owned()
    } else {
        format!("Image from {host}")
    };
    h_flex()
        .w(px(360.0))
        .max_w_full()
        .px_3()
        .py_2p5()
        .gap_3()
        .items_center()
        .child(
            Icon::new(KitIcon::Image)
                .size(ICON_LG)
                .text_color(rush.icon),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child("Not loaded in the app"),
                ),
        )
        .child(
            crate::theme::secondary_button(SharedString::from(format!(
                "{element_id}-open-web-image"
            )))
            .label("Open in Browser")
            .on_click(move |_, _, cx| crate::views::links::open_message_link(&url, cx)),
        )
        .into_any_element()
}

fn render_image_fallback(source: &str, rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .px_3()
        .py_3()
        .gap_2()
        .items_center()
        .child(
            Icon::new(IconName::Info)
                .size(ICON_SM)
                .text_color(rush.text_muted),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text_muted)
                        .child("Image preview unavailable"),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .truncate()
                        .child(source.to_owned()),
                ),
        )
        .into_any_element()
}

/// Links on lines of their own (a reply's sources, say) as one flat list: each row is the
/// link's title over its address, opened by a click. No frame: the rows sit in the reply.
fn render_link_attachment_bubble(
    element_id: SharedString,
    items: Vec<(String, String)>,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .min_w_0()
        .children(items.into_iter().enumerate().map(|(ix, (label, url))| {
            let row_id = SharedString::from(format!("{element_id}-link-{ix}"));
            if let Some(card) = super::artifact_card::card(row_id.clone(), &label, &url) {
                return card;
            }
            if let Some(media) =
                crate::views::file_page::InlineMedia::new(row_id.clone(), &label, &url)
            {
                return media.into_any_element();
            }
            let openable = is_openable_message_link(&url);
            let attachment = source_link_id(&url)
                .map(|_| crate::views::composer::attachment_category(&label, false));
            let subtitle = if let Some(category) = attachment {
                category.kind_description(&label)
            } else if openable {
                link_address(&url)
            } else {
                url.clone()
            };
            // A link reads as one, as in Slack: link colour, underlined under the pointer, and
            // no fill of its own inside the message's.
            let title = div()
                .id(SharedString::from(format!("{row_id}-title")))
                .type_size(TYPE_SECONDARY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(if openable {
                    rush.accent_text
                } else {
                    rush.text
                })
                .truncate()
                .when(openable, |d| {
                    d.group_hover(row_id.clone(), |s| s.underline())
                })
                .child(label);
            let address = div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .truncate()
                .child(subtitle);
            let text = v_flex().flex_1().min_w_0().child(title).child(address);
            let row = h_flex()
                .id(row_id.clone())
                .group(row_id)
                .w_full()
                .items_center()
                .gap_2()
                .py_1();
            if openable {
                let href = url.clone();
                let menu_href = url.clone();
                let is_web = crate::views::links::is_web_url(&url);
                let row = row
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        crate::views::links::open_message_link(&href, cx);
                    })
                    .child(
                        attachment
                            .map_or_else(|| link_icon(&url), |category| Icon::new(category.icon()))
                            .size(ICON_SM)
                            .text_color(rush.text_muted),
                    )
                    .child(text);
                if is_web {
                    row.context_menu(move |menu, _, cx| {
                        crate::views::links::web_link_context_menu(menu, menu_href.clone(), cx)
                    })
                    .into_any_element()
                } else {
                    row.into_any_element()
                }
            } else {
                let copy_id = SharedString::from(format!("{element_id}-link-copy-{ix}"));
                row.child(
                    Icon::new(IconName::FileText)
                        .size(ICON_SM)
                        .text_color(rush.text_muted),
                )
                .child(text)
                .child(Clipboard::new(copy_id).value(url).tooltip("Copy path"))
                .into_any_element()
            }
        }))
        .into_any_element()
}

/// A file of My Space or on this computer shows what it is; any other link leaves the app.
fn link_icon(url: &str) -> Icon {
    match message_link(url) {
        MessageLink::SpaceFile { path, .. } => Icon::new(crate::views::composer::path_icon(&path)),
        MessageLink::LocalFile(path) => {
            Icon::new(crate::views::composer::path_icon(&path.to_string_lossy()))
        }
        _ => Icon::new(IconName::ExternalLink),
    }
}

/// A web address as a person reads it: no scheme, `www.` or trailing slash. A file of My Space
/// goes by its path there; a local file abbreviates the home directory to `~/`.
fn link_address(url: &str) -> String {
    match message_link(url) {
        MessageLink::SpaceFile { path, .. } => return path,
        MessageLink::LocalFile(path) => {
            if let Some(home) = dirs::home_dir()
                && let Ok(rel) = path.strip_prefix(&home)
            {
                return format!("~/{}", rel.display());
            }
            return path.display().to_string();
        }
        _ => {}
    }
    let bare = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let bare = bare.strip_prefix("www.").unwrap_or(bare);
    bare.strip_suffix('/').unwrap_or(bare).to_owned()
}

type ActionHandler = crate::native_ui::renderer::ActionHandler;

/// A widget's send button in a chat: the text goes out as the user's next message.
pub(crate) fn chat_send_handler(
    cx: &mut Context<crate::views::chat::view::ChatView>,
) -> ActionHandler {
    let view = cx.entity().downgrade();
    Rc::new(move |text, _, cx| {
        let _ = view.update(cx, |this, cx| this.send_text(text, cx));
    })
}

pub(crate) fn render_ui_widget_bubble(
    element_id: SharedString,
    widget: &UiWidgetData,
    show_code: bool,
    rush: RushTheme,
    md_style: TextViewStyle,
    cx: &mut Context<crate::views::chat::view::ChatView>,
) -> AnyElement {
    let on_action = chat_send_handler(cx);

    NativeUiWidgetBubble {
        element_id,
        widget: widget.clone(),
        show_code,
        rush,
        md_style,
        toggle_widget_id: widget.id.clone(),
        toggle_view: cx.entity().clone(),
        on_action,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct NativeUiWidgetBubble {
    element_id: SharedString,
    widget: UiWidgetData,
    show_code: bool,
    rush: RushTheme,
    md_style: TextViewStyle,
    toggle_widget_id: String,
    toggle_view: gpui::Entity<crate::views::chat::view::ChatView>,
    on_action: crate::native_ui::renderer::ActionHandler,
}

impl RenderOnce for NativeUiWidgetBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let reset_state = window.use_keyed_state(
            (
                gpui::ElementId::from(self.element_id.clone()),
                "native-widget-reset",
            ),
            cx,
            |_, _| 0_u64,
        );
        let reset_nonce = *reset_state.read(cx);

        let parsed_spec = crate::native_ui::spec::from_value(&self.widget.spec);
        let code_text = widget_code_text(&self.widget.spec);

        let toggle_view = self.toggle_view;
        let toggle_id = self.toggle_widget_id;
        let reset_click = reset_state.clone();

        render_ui_card_frame(UiCardFrameArgs {
            element_id: self.element_id,
            title: Some(self.widget.title),
            fallback_summary: self.widget.summary,
            parsed_spec,
            code_text,
            show_code: self.show_code,
            reset_nonce,
            rush: self.rush,
            md_style: self.md_style,
            on_action: self.on_action,
            on_toggle_code: Rc::new(move |_, cx| {
                toggle_view.update(cx, |this, cx| {
                    this.toggle_widget_code(toggle_id.clone(), cx);
                });
            }),
            on_reset: Rc::new(move |_, cx| {
                reset_click.update(cx, |n, cx| {
                    *n = n.wrapping_add(1);
                    cx.notify();
                });
            }),
        })
    }
}

type UiCardCallback = Rc<dyn Fn(&mut Window, &mut App)>;

struct UiCardFrameArgs {
    element_id: SharedString,
    /// Shown as a plain heading above the view; none when the spec has no title.
    title: Option<String>,
    fallback_summary: String,
    parsed_spec: Option<crate::native_ui::spec::UiSpec>,
    code_text: String,
    show_code: bool,
    reset_nonce: u64,
    rush: RushTheme,
    md_style: TextViewStyle,
    on_action: crate::native_ui::renderer::ActionHandler,
    on_toggle_code: UiCardCallback,
    on_reset: UiCardCallback,
}

/// A widget as part of the message: its parts sit in the reply like text and tables do, with
/// no frame of its own. Code, copy and reset open on right-click, and code also from the
/// message's More menu.
fn render_ui_card_frame(args: UiCardFrameArgs) -> AnyElement {
    let UiCardFrameArgs {
        element_id,
        title,
        fallback_summary,
        parsed_spec,
        code_text,
        show_code,
        reset_nonce,
        rush,
        md_style,
        on_action,
        on_toggle_code,
        on_reset,
    } = args;
    let can_reset = parsed_spec.is_some();

    let view = if show_code {
        // The widget's own menu copies the code, so the card goes without a second one.
        let fence = fence_for_code(&code_text);
        code_card(
            SharedString::from(format!("{element_id}-src")),
            format!("{fence}yaml\n{code_text}\n{fence}"),
            rush,
            md_style,
        )
    } else if let Some(spec) = parsed_spec {
        crate::native_ui::renderer::NativeUiWidget::new(
            SharedString::from(format!("{element_id}-native")),
            spec,
            rush,
            reset_nonce,
            on_action,
        )
        .into_any_element()
    } else {
        div()
            .w_full()
            .prose_size(TYPE_BODY)
            .text_color(rush.text)
            .child(fallback_summary)
            .into_any_element()
    };

    let content = v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .when_some(title.filter(|t| !t.trim().is_empty()), |col, title| {
            col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .type_size(TYPE_BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text)
                    .child(title),
            )
        })
        .child(view)
        .into_any_element();

    let menu = PartActions::new("Widget", move |menu, _, _| {
        let toggle = on_toggle_code.clone();
        let reset = on_reset.clone();
        let spec = code_text.clone();
        let menu = menu
            .item(
                MenuItem::new(if show_code { "Show View" } else { "View Code" })
                    .on_click(move |_, window, cx| toggle(window, cx)),
            )
            .item(MenuItem::new("Copy Code").on_click(move |_, _, cx| {
                copy_to_clipboard(spec.clone(), cx);
            }));
        if can_reset {
            menu.separator()
                .item(MenuItem::new("Reset").on_click(move |_, window, cx| reset(window, cx)))
        } else {
            menu
        }
    });
    with_part_menu(
        SharedString::from(format!("{element_id}-widget")),
        true,
        content,
        menu,
    )
}

#[derive(IntoElement)]
struct InlineUiBubble {
    element_id: SharedString,
    copy_prefix: SharedString,
    source: String,
    closed: bool,
    rush: RushTheme,
    md_style: TextViewStyle,
    on_send: Option<ActionHandler>,
}

impl RenderOnce for InlineUiBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if !self.closed {
            return h_flex()
                .id(SharedString::from(format!(
                    "{}-inline-ui-loading",
                    self.element_id
                )))
                .w_full()
                .gap_2()
                .items_center()
                .type_size(TYPE_MICRO)
                .text_color(self.rush.text_muted)
                .child(
                    Icon::new(KitIcon::AppWindow)
                        .size(ICON_SM)
                        .text_color(self.rush.accent_text),
                )
                .child("Building interactive view…")
                .into_any_element();
        }

        let Ok(spec) = crate::native_ui::spec::from_yaml_str(&self.source) else {
            return render_code_block_bubble(
                self.element_id,
                self.copy_prefix,
                Some("yaml".to_owned()),
                self.source,
                self.rush,
                self.md_style,
            );
        };

        let show_code_state = window.use_keyed_state(
            (
                gpui::ElementId::from(self.element_id.clone()),
                "inline-ui-code",
            ),
            cx,
            |_, _| false,
        );
        let reset_state = window.use_keyed_state(
            (
                gpui::ElementId::from(self.element_id.clone()),
                "inline-ui-reset",
            ),
            cx,
            |_, _| 0_u64,
        );
        let show_code = *show_code_state.read(cx);
        let reset_nonce = *reset_state.read(cx);
        let title = spec.title.clone();
        let fallback_summary = spec
            .summary
            .clone()
            .or_else(|| title.clone())
            .unwrap_or_default();
        let toggle_handle = show_code_state.clone();
        let reset_handle = reset_state.clone();
        // Where nothing can be sent (a capture), a send button copies its text.
        let on_action = self.on_send.unwrap_or_else(|| {
            Rc::new(|text, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text)))
        });

        render_ui_card_frame(UiCardFrameArgs {
            element_id: self.element_id,
            title,
            fallback_summary,
            parsed_spec: Some(spec),
            code_text: self.source,
            show_code,
            reset_nonce,
            rush: self.rush,
            md_style: self.md_style,
            on_action,
            on_toggle_code: Rc::new(move |_, cx| {
                toggle_handle.update(cx, |flag, cx| {
                    *flag = !*flag;
                    cx.notify();
                });
            }),
            on_reset: Rc::new(move |_, cx| {
                reset_handle.update(cx, |n, cx| {
                    *n = n.wrapping_add(1);
                    cx.notify();
                });
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_adjacent_prose_and_preserves_inline_formatting() {
        let md = "\nFirst paragraph with `inline_code()` and [a link](https://example.com).\n\n\nSecond paragraph.\n";
        let bubbles = segment_message_bubbles(md);
        assert_eq!(
            bubbles,
            vec![MessageBubble::Prose(
                "First paragraph with `inline_code()` and [a link](https://example.com).\n\nSecond paragraph."
                    .to_owned()
            )]
        );
    }

    #[test]
    fn never_emits_empty_bubbles() {
        assert!(segment_message_bubbles("").is_empty());
        assert!(segment_message_bubbles("   \n\n\t\n").is_empty());
    }

    #[test]
    fn gfm_table_between_numbered_items_is_a_native_chat_table() {
        let md = "1. Ba góc nhìn độc lập\n| Góc nhìn | Nhận xét |\n|---|---|\n| Nội dung | Tốt |\n2. Cảm giác thiếu xuất hiện ở đâu?\n- 0–2s: Mở đầu tốt";
        let bubbles = segment_message_bubbles(md);
        assert!(matches!(bubbles.as_slice(), [
            MessageBubble::Prose(first),
            MessageBubble::DataTable { rows, .. },
            MessageBubble::Prose(last),
        ] if first == "1. Ba góc nhìn độc lập" && rows.len() == 1 && last.starts_with("2. Cảm giác")));
    }

    #[test]
    fn parses_gfm_pipe_table_and_keeps_malformed_tables_in_prose() {
        let md = "Summary:\n\n| Name | Role | Status |\n| :--- | :---: | ---: |\n| Alice | Admin | Active |\n| Bob | User | Pending |\n\nDone.";
        let bubbles = segment_message_bubbles(md);
        assert_eq!(
            bubbles,
            vec![
                MessageBubble::Prose("Summary:".to_owned()),
                MessageBubble::DataTable {
                    headers: vec!["Name".to_owned(), "Role".to_owned(), "Status".to_owned()],
                    rows: vec![
                        vec!["Alice".to_owned(), "Admin".to_owned(), "Active".to_owned()],
                        vec!["Bob".to_owned(), "User".to_owned(), "Pending".to_owned()],
                    ],
                    raw_markdown: "| Name | Role | Status |\n| :--- | :---: | ---: |\n| Alice | Admin | Active |\n| Bob | User | Pending |".to_owned(),
                },
                MessageBubble::Prose("Done.".to_owned()),
            ]
        );

        let header_only_table = "| Metric | Value |\n| --- | --- |";
        assert_eq!(
            segment_message_bubbles(header_only_table),
            vec![MessageBubble::DataTable {
                headers: vec!["Metric".to_owned(), "Value".to_owned()],
                rows: vec![],
                raw_markdown: header_only_table.to_owned(),
            }]
        );

        let malformed = "| Name | Role |\n| --- | not-a-sep |\n| Alice | Admin |";
        assert_eq!(
            segment_message_bubbles(malformed),
            vec![MessageBubble::Prose(malformed.to_owned())]
        );

        let mismatched_cols = "| Name | Role |\n| --- | --- | --- |\n| Alice | Admin |";
        assert_eq!(
            segment_message_bubbles(mismatched_cols),
            vec![MessageBubble::Prose(mismatched_cols.to_owned())]
        );

        let escaped_and_ragged =
            "| Key | Val |\n| --- | --- |\n| a | trailing\\| |\n| b | c | extra |";
        assert_eq!(
            segment_message_bubbles(escaped_and_ragged),
            vec![MessageBubble::DataTable {
                headers: vec!["Key".to_owned(), "Val".to_owned()],
                rows: vec![
                    vec!["a".to_owned(), "trailing|".to_owned()],
                    vec!["b".to_owned(), "c".to_owned()],
                ],
                raw_markdown: escaped_and_ragged.to_owned(),
            }]
        );
    }

    #[test]
    fn parses_fenced_data_and_code_blocks_including_unclosed() {
        let md = "```rust\nfn hi() {}\n```\n\n```yaml\nname: rushdino\nport: 8080\n```\n\n```CSV\na,b\n1,2\n```";
        let bubbles = segment_message_bubbles(md);
        assert_eq!(
            bubbles,
            vec![
                MessageBubble::CodeBlock {
                    language: Some("rust".to_owned()),
                    code: "fn hi() {}".to_owned(),
                },
                MessageBubble::DataBlock {
                    format: "yaml".to_owned(),
                    raw: "name: rushdino\nport: 8080".to_owned(),
                },
                MessageBubble::DataBlock {
                    format: "csv".to_owned(),
                    raw: "a,b\n1,2".to_owned(),
                },
            ]
        );

        let unclosed_code = "```python\nprint(1)";
        assert_eq!(
            segment_message_bubbles(unclosed_code),
            vec![MessageBubble::CodeBlock {
                language: Some("python".to_owned()),
                code: "print(1)".to_owned(),
            }]
        );

        let unclosed_data = "```toml\n[package]\nname = \"app\"";
        assert_eq!(
            segment_message_bubbles(unclosed_data),
            vec![MessageBubble::DataBlock {
                format: "toml".to_owned(),
                raw: "[package]\nname = \"app\"".to_owned(),
            }]
        );
    }

    #[test]
    fn parses_standalone_raw_json_object_and_array() {
        let obj = "{\n  \"ok\": true,\n  \"count\": 3\n}";
        assert_eq!(
            segment_message_bubbles(obj),
            vec![MessageBubble::DataBlock {
                format: "json".to_owned(),
                raw: obj.to_owned(),
            }]
        );

        let arr = "[1, 2, 3]";
        assert_eq!(
            segment_message_bubbles(arr),
            vec![MessageBubble::DataBlock {
                format: "json".to_owned(),
                raw: arr.to_owned(),
            }]
        );

        let obj_arr = "[{\"a\": 1}]";
        assert_eq!(
            segment_message_bubbles(obj_arr),
            vec![MessageBubble::DataBlock {
                format: "json".to_owned(),
                raw: obj_arr.to_owned(),
            }]
        );

        for token in ["[404]", "[1]", "[]", "{not valid json}"] {
            assert_eq!(
                segment_message_bubbles(token),
                vec![MessageBubble::Prose(token.to_owned())]
            );
        }
    }

    #[test]
    fn parses_standalone_images_and_keeps_inline_and_non_image_paths_in_prose() {
        let md = "![Chart](https://example.com/chart.png)\n\n![](~/Desktop/shot.webp)\n\n![Vector](~/Desktop/logo.svg)\n\n![Bitmap](~/Desktop/pic.bmp)\n\n![Local](file:///tmp/out.jpg)\n\n![Photo](assets/pic.jpeg)\n\nLook at ![inline](https://example.com/a.png) here.\n\n![Unknown](relative/no-ext)\n\n![Notes](~/notes.txt)";
        let bubbles = segment_message_bubbles(md);
        assert_eq!(
            bubbles,
            vec![
                MessageBubble::Image {
                    source: "https://example.com/chart.png".to_owned(),
                    alt: Some("Chart".to_owned()),
                },
                MessageBubble::Image {
                    source: "~/Desktop/shot.webp".to_owned(),
                    alt: None,
                },
                MessageBubble::Image {
                    source: "~/Desktop/logo.svg".to_owned(),
                    alt: Some("Vector".to_owned()),
                },
                MessageBubble::Image {
                    source: "~/Desktop/pic.bmp".to_owned(),
                    alt: Some("Bitmap".to_owned()),
                },
                MessageBubble::Image {
                    source: "file:///tmp/out.jpg".to_owned(),
                    alt: Some("Local".to_owned()),
                },
                MessageBubble::Image {
                    source: "assets/pic.jpeg".to_owned(),
                    alt: Some("Photo".to_owned()),
                },
                MessageBubble::Prose(
                    "Look at ![inline](https://example.com/a.png) here.\n\n![Unknown](relative/no-ext)\n\n![Notes](~/notes.txt)"
                        .to_owned()
                ),
            ]
        );
    }

    #[test]
    fn parses_link_attachment_blocks_and_preserves_mixed_and_badge_links_as_prose() {
        let md = "Resources:\n\n- [Docs](https://docs.rushdino.app)\n[Wiki](https://en.wikipedia.org/wiki/Rust_(programming_language))\n\n[![badge](https://img.shields.io/badge/ci-pass.svg)](https://example.com/ci)\n\nMixed:\n- [One](https://example.com)\n- Plain bullet";
        let bubbles = segment_message_bubbles(md);
        assert_eq!(
            bubbles,
            vec![
                MessageBubble::Prose("Resources:".to_owned()),
                MessageBubble::LinkAttachment {
                    items: vec![
                        ("Docs".to_owned(), "https://docs.rushdino.app".to_owned()),
                        (
                            "Wiki".to_owned(),
                            "https://en.wikipedia.org/wiki/Rust_(programming_language)".to_owned(),
                        ),
                    ],
                },
                MessageBubble::Prose(
                    "[![badge](https://img.shields.io/badge/ci-pass.svg)](https://example.com/ci)\n\nMixed:\n- [One](https://example.com)\n- Plain bullet".to_owned()
                ),
            ]
        );
    }

    // Slack-like messages: parts carry no buttons, so a part's actions must reach the message's
    // More menu under a name the reader can tell apart, or they would be lost.
    #[test]
    fn a_messages_more_menu_names_each_part_with_actions_and_numbers_repeats() {
        let md = "Two tables and some code.\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n| C |\n| --- |\n| 3 |\n\n[Docs](https://example.com)\n\n![chart](/tmp/chart.png)";
        let bubbles = segment_message_bubbles(md);
        let mut parts: Vec<PartActions> = bubbles.iter().filter_map(part_actions).collect();
        number_repeated_labels(&mut parts);
        assert_eq!(
            parts.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(),
            ["Table 1", "Code", "Table 2", "Image"],
            "prose and links have no actions of their own"
        );
        assert!(message_menu(None, Vec::new()).is_none(), "nothing to open");
        assert!(message_menu(Some("hi".into()), Vec::new()).is_some());
    }

    // Failure cases: sources with blank lines between them become one framed card each, a
    // link list run on past the prose after it, an address keeps its scheme and `www.`, or a
    // file of My Space goes by its internal address.
    #[test]
    fn links_on_their_own_lines_are_one_list_whatever_the_blank_lines_between() {
        let md = "**Sources:**\n\n[Paper](https://arxiv.org/abs/2612.05507)\n\n[Card](https://www.huggingface.co/nvidia/)\n\nThat is all.\n\n[Later](https://example.com)";
        let bubbles = segment_message_bubbles(md);
        assert_eq!(
            bubbles,
            vec![
                MessageBubble::Prose("**Sources:**".to_owned()),
                MessageBubble::LinkAttachment {
                    items: vec![
                        (
                            "Paper".to_owned(),
                            "https://arxiv.org/abs/2612.05507".to_owned()
                        ),
                        (
                            "Card".to_owned(),
                            "https://www.huggingface.co/nvidia/".to_owned()
                        ),
                    ],
                },
                MessageBubble::Prose("That is all.".to_owned()),
                MessageBubble::LinkAttachment {
                    items: vec![("Later".to_owned(), "https://example.com".to_owned())],
                },
            ]
        );
        assert_eq!(
            link_address("https://arxiv.org/abs/2612.05507"),
            "arxiv.org/abs/2612.05507"
        );
        assert_eq!(
            link_address("https://www.huggingface.co/nvidia/"),
            "huggingface.co/nvidia"
        );
        assert_eq!(
            link_address("rushdino://space/s1/B%C3%A1o%20c%C3%A1o%2FQu%C3%BD%201.csv"),
            "Báo cáo/Quý 1.csv"
        );
    }

    #[test]
    fn bot_attachments_keep_captions_and_route_images_separately_from_files() {
        let uri = format!("rushdino://source/{}", "a".repeat(64));
        assert_eq!(attachment_label(r"clip\_01\[v2\].mp4"), "clip_01[v2].mp4");
        let space = "rushdino://space/s1/report%20file.pdf";
        let text = format!(
            "Files\n![Đồ thị.png]({uri})\n[clip.mp4]({uri})\n[voice.wav]({uri})\n[report file.pdf]({space})\nDone"
        );
        assert_eq!(
            segment_message_bubbles(&text),
            vec![
                MessageBubble::Prose("Files".into()),
                MessageBubble::Image {
                    source: uri.clone(),
                    alt: Some("Đồ thị.png".into())
                },
                MessageBubble::LinkAttachment {
                    items: vec![
                        ("clip.mp4".into(), uri.clone()),
                        ("voice.wav".into(), uri),
                        ("report file.pdf".into(), space.into()),
                    ]
                },
                MessageBubble::Prose("Done".into()),
            ]
        );
        for invalid in ["rushdino://source/bad.png", "rushdino://source/123"] {
            assert!(!is_supported_image_target(invalid));
            assert!(!is_openable_message_link(invalid));
        }
    }

    #[test]
    fn artifact_previews_keep_prose_and_skip_code_and_duplicates() {
        let link = "[Kế hoạch](rushdino://space/personal/plan.md)";
        let text = format!("Xem {link} và {link}. `[Code](rushdino://space/personal/code.rs)`");
        let parts = segment_message_bubbles(&text);
        assert!(
            matches!(&parts[..], [MessageBubble::Prose(body), MessageBubble::LinkAttachment {items}] if body == &text && items.len() == 1 && items[0].0 == "Kế hoạch")
        );
        assert_eq!(segment_message_bubbles(&format!("{text}\n{link}")).len(), 2);
    }

    #[test]
    fn artifact_inline_media_and_projects_have_one_card_each() {
        let single = segment_message_bubbles("![Map](rushdino://space/s/map.png)");
        assert!(
            matches!(&single[..], [MessageBubble::LinkAttachment { items }] if items.len() == 1)
        );
        let text = "![Map](rushdino://space/s/map.png) and [Map](rushdino://space/s/map.png) plus [Deck](rushdino://space/s/a.slides) and [Video](rushdino://space/s/a.mp4)";
        let parts = segment_message_bubbles(text);
        assert!(
            matches!(parts.last(), Some(MessageBubble::LinkAttachment { items }) if items.len() == 3)
        );
    }

    #[test]
    fn validates_openable_message_links() {
        assert!(is_openable_message_link("https://docs.rushdino.app"));
        assert!(is_openable_message_link("http://localhost:8080"));
        assert!(is_openable_message_link("rushdino://space/s1/readme.md"));
        assert!(is_openable_message_link("file:///tmp/out.png"));
        assert!(!is_openable_message_link("file:///etc/passwd"));
        assert!(!is_openable_message_link("file://evil.example/a.mp4"));
        assert!(!is_openable_message_link("~/Desktop/shot.png"));
        assert!(!is_openable_message_link("assets/pic.jpeg"));
    }

    #[test]
    fn resolves_local_and_remote_image_targets() {
        assert!(matches!(
            resolve_image_target("https://example.com/a.png"),
            ResolvedImageTarget::Remote(u) if u == "https://example.com/a.png"
        ));
        assert!(matches!(
            resolve_image_target("file:///tmp/test%20image.png"),
            ResolvedImageTarget::Local(p) if p == std::path::Path::new("/tmp/test image.png")
        ));
        if let Some(home) = dirs::home_dir() {
            assert!(matches!(
                resolve_image_target("~/Downloads/shot.png"),
                ResolvedImageTarget::Local(p) if p == home.join("Downloads/shot.png")
            ));
        }
    }

    #[test]
    fn serializes_table_for_csv_tsv_and_json_actions() {
        let headers = vec!["Name".to_owned(), "Notes".to_owned(), "Name".to_owned()];
        let rows = vec![
            vec![
                "Alice, \"A\"".to_owned(),
                "line 1\nline 2\tok".to_owned(),
                "x".to_owned(),
            ],
            vec!["Bob".to_owned()],
        ];

        assert_eq!(
            table_to_csv(&headers, &rows),
            "Name,Notes,Name\n\"Alice, \"\"A\"\"\",\"line 1\nline 2\tok\",x\nBob,,"
        );
        assert_eq!(
            table_text(&headers, &rows),
            "Name\tNotes\tName\nAlice, \"A\"\tline 1 line 2 ok\tx\nBob\t\t"
        );
        let parsed: serde_json::Value = serde_json::from_str(&table_to_json(&headers, &rows))
            .expect("table_to_json produces valid JSON");
        assert_eq!(
            parsed,
            serde_json::json!([
                {
                    "Name": "Alice, \"A\"",
                    "Notes": "line 1\nline 2\tok",
                    "Name_2": "x"
                },
                {
                    "Name": "Bob",
                    "Notes": "",
                    "Name_2": ""
                }
            ])
        );
    }

    #[test]
    fn maps_code_and_data_extensions() {
        assert_eq!(code_file_extension(Some("rust")), "rs");
        assert_eq!(code_file_extension(Some("TypeScript")), "ts");
        assert_eq!(code_file_extension(None), "txt");
        assert_eq!(data_file_extension("yml"), "yaml");
        assert_eq!(data_file_extension("json"), "json");
        assert_eq!(data_file_extension("unknown"), "txt");
    }

    #[test]
    fn detects_prose_segments_starting_with_markdown_heading() {
        assert!(prose_starts_with_heading("# Title\nBody"));
        assert!(prose_starts_with_heading("  ### 2. Quy trình vận hành"));
        assert!(prose_starts_with_heading("###### Sixth"));
        assert!(!prose_starts_with_heading("####### Too deep"));
        assert!(!prose_starts_with_heading("#hashtag"));
        assert!(!prose_starts_with_heading("Normal paragraph"));
    }

    #[test]
    fn segments_mermaid_and_diagram_fences_into_diagram_bubbles() {
        let md = "Architecture:\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n```diagram\nsequenceDiagram\n  U->>A: Ping\n```\n\nDone.";
        let bubbles = segment_message_bubbles(md);
        assert_eq!(
            bubbles,
            vec![
                MessageBubble::Prose("Architecture:".to_owned()),
                MessageBubble::Diagram {
                    language: "mermaid".to_owned(),
                    source: "flowchart LR\n  A --> B".to_owned(),
                },
                MessageBubble::Diagram {
                    language: "diagram".to_owned(),
                    source: "sequenceDiagram\n  U->>A: Ping".to_owned(),
                },
                MessageBubble::Prose("Done.".to_owned()),
            ]
        );
    }

    #[test]
    fn segments_inline_yaml_ui_fences_closed_and_streaming() {
        let closed_md = "Here is an estimate:\n\n```ui\ntitle: Cloud Cost\nblocks:\n  - type: kpi\n    label: Monthly\n    value: 42\n```\n\nLet me know.";
        assert_eq!(
            segment_message_bubbles(closed_md),
            vec![
                MessageBubble::Prose("Here is an estimate:".to_owned()),
                MessageBubble::UiCard {
                    source: "title: Cloud Cost\nblocks:\n  - type: kpi\n    label: Monthly\n    value: 42".to_owned(),
                    closed: true,
                },
                MessageBubble::Prose("Let me know.".to_owned()),
            ]
        );

        let streaming_md = "Working:\n\n```rushui\ntitle: Partial\nblocks:\n  - type: kpi";
        assert_eq!(
            segment_message_bubbles(streaming_md),
            vec![
                MessageBubble::Prose("Working:".to_owned()),
                MessageBubble::UiCard {
                    source: "title: Partial\nblocks:\n  - type: kpi".to_owned(),
                    closed: false,
                },
            ]
        );
    }
}
