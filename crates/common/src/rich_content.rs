use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AppError, Result};

pub const MAX_UI_WIDGET_TITLE_CHARS: usize = 160;
pub const MAX_UI_WIDGET_SPEC_BYTES: usize = 65_536;
pub const MAX_UI_WIDGET_SUMMARY_CHARS: usize = 2_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RichContent {
    pub fallback_text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<RichContentBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RichContentBlock {
    FormattedText {
        text: String,
        format: TextFormat,
    },
    CodeBlock {
        code: String,
        language: Option<String>,
    },
    LinkList {
        items: Vec<LinkTarget>,
    },
    Image {
        url: String,
        alt: Option<String>,
    },
    LinkButtons {
        items: Vec<LinkTarget>,
    },
    UiWidget {
        id: String,
        title: String,
        spec: Value,
        summary: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextFormat {
    PlainText,
    Markdown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkTarget {
    pub label: String,
    pub url: String,
}

impl RichContent {
    pub fn plain_text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            fallback_text: text.clone(),
            blocks: if text.trim().is_empty() {
                Vec::new()
            } else {
                vec![RichContentBlock::FormattedText {
                    text,
                    format: TextFormat::PlainText,
                }]
            },
        }
    }

    pub fn from_tool_value(value: &Value) -> Result<Self> {
        let rich_content = serde_json::from_value::<Self>(value.clone())
            .map_err(|err| AppError::Validation(format!("invalid rich content payload: {err}")))?;
        rich_content.validate()?;
        Ok(rich_content)
    }

    /// Parses a YAML (or JSON) UI specification into a JSON `Value`, rejecting blank or oversized specs.
    pub fn parse_ui_yaml(raw: &str) -> Result<Value> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation("ui spec cannot be empty".to_owned()));
        }
        if trimmed.len() > MAX_UI_WIDGET_SPEC_BYTES {
            return Err(AppError::Validation(format!(
                "ui_widget spec exceeds {MAX_UI_WIDGET_SPEC_BYTES} bytes"
            )));
        }
        let value: Value = serde_yaml::from_str(trimmed)
            .map_err(|err| AppError::Validation(format!("invalid YAML UI spec: {err}")))?;
        if !value.is_object() {
            return Err(AppError::Validation(
                "ui_widget spec must be a YAML mapping / object".to_owned(),
            ));
        }
        let encoded_len = serde_json::to_vec(&value).map_or(usize::MAX, |b| b.len());
        if encoded_len > MAX_UI_WIDGET_SPEC_BYTES {
            return Err(AppError::Validation(format!(
                "ui_widget spec exceeds {MAX_UI_WIDGET_SPEC_BYTES} bytes"
            )));
        }
        Ok(value)
    }

    pub fn from_markdown(markdown: impl Into<String>) -> Self {
        let markdown = markdown.into().trim().to_owned();
        if markdown.is_empty() {
            return Self::plain_text(String::new());
        }
        // A JSON reply is data, not Markdown: rendering it would drop escapes and emphasis marks.
        if markdown.starts_with(['{', '['])
            && serde_json::from_str::<serde::de::IgnoredAny>(&markdown).is_ok()
        {
            return Self::plain_text(markdown);
        }

        let blocks = parse_blocks(&markdown);
        let fallback_text = render_blocks_as_plain_text(&blocks);

        Self {
            fallback_text: if fallback_text.trim().is_empty() {
                markdown_to_plain_text(&markdown)
            } else {
                fallback_text
            },
            blocks,
        }
    }

    /// The content as Markdown, for a reader that takes it: formatting and file links stay,
    /// which [`Self::fallback_text`] drops.
    pub fn markdown(&self) -> String {
        self.render_markdown(true)
    }

    /// Markdown accompanying native widgets, without repeating their preview text.
    pub fn markdown_without_widgets(&self) -> String {
        self.render_markdown(false)
    }

    fn render_markdown(&self, include_widgets: bool) -> String {
        let blocks: Vec<String> = self
            .blocks
            .iter()
            .filter(|block| include_widgets || !matches!(block, RichContentBlock::UiWidget { .. }))
            .map(|block| match block {
                RichContentBlock::FormattedText { text, .. } => text.clone(),
                RichContentBlock::LinkList { items } => items
                    .iter()
                    .map(|item| format!("- {}", markdown_link(item)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                RichContentBlock::LinkButtons { items } => items
                    .iter()
                    .map(markdown_link)
                    .collect::<Vec<_>>()
                    .join("\n"),
                RichContentBlock::Image { url, alt } => {
                    format!("![{}]({url})", alt.as_deref().unwrap_or_default())
                }
                RichContentBlock::CodeBlock { .. } | RichContentBlock::UiWidget { .. } => {
                    render_plain_text_block(block)
                }
            })
            .filter(|block| !block.trim().is_empty())
            .collect();
        blocks.join("\n\n")
    }

    pub fn validate(&self) -> Result<()> {
        if self.fallback_text.trim().is_empty() {
            return Err(AppError::Validation("fallback_text is required".to_owned()));
        }

        if self.blocks.is_empty() {
            return Err(AppError::Validation(
                "rich content requires at least one block".to_owned(),
            ));
        }

        for block in &self.blocks {
            match block {
                RichContentBlock::FormattedText { text, .. } => {
                    if text.trim().is_empty() {
                        return Err(AppError::Validation(
                            "formatted_text block cannot be empty".to_owned(),
                        ));
                    }
                }
                RichContentBlock::CodeBlock { code, .. } => {
                    if code.trim().is_empty() {
                        return Err(AppError::Validation(
                            "code_block block cannot be empty".to_owned(),
                        ));
                    }
                }
                RichContentBlock::LinkList { items } => {
                    validate_link_targets(items, false)?;
                }
                RichContentBlock::Image { url, .. } => {
                    validate_http_url(url)?;
                }
                RichContentBlock::LinkButtons { items } => {
                    validate_link_targets(items, true)?;
                    if items.len() > 3 {
                        return Err(AppError::Validation(
                            "link_buttons supports at most 3 buttons".to_owned(),
                        ));
                    }
                }
                RichContentBlock::UiWidget {
                    id,
                    title,
                    spec,
                    summary,
                } => {
                    if id.trim().is_empty() {
                        return Err(AppError::Validation(
                            "ui_widget id cannot be empty".to_owned(),
                        ));
                    }
                    let title_len = title.trim().chars().count();
                    if title_len == 0 || title_len > MAX_UI_WIDGET_TITLE_CHARS {
                        return Err(AppError::Validation(format!(
                            "ui_widget title must contain 1 to {MAX_UI_WIDGET_TITLE_CHARS} characters"
                        )));
                    }
                    if !spec.is_object() {
                        return Err(AppError::Validation(
                            "ui_widget spec must be a JSON object".to_owned(),
                        ));
                    }
                    let spec_len = serde_json::to_vec(spec).map_or(usize::MAX, |b| b.len());
                    if spec_len > MAX_UI_WIDGET_SPEC_BYTES {
                        return Err(AppError::Validation(format!(
                            "ui_widget spec exceeds {MAX_UI_WIDGET_SPEC_BYTES} bytes"
                        )));
                    }
                    let summary_len = summary.trim().chars().count();
                    if summary_len == 0 || summary_len > MAX_UI_WIDGET_SUMMARY_CHARS {
                        return Err(AppError::Validation(format!(
                            "ui_widget summary must contain 1 to {MAX_UI_WIDGET_SUMMARY_CHARS} characters"
                        )));
                    }
                }
            }
        }

        Ok(())
    }
}

fn validate_link_targets(items: &[LinkTarget], is_button_row: bool) -> Result<()> {
    if items.is_empty() {
        let label = if is_button_row {
            "link_buttons"
        } else {
            "link_list"
        };
        return Err(AppError::Validation(format!(
            "{label} requires at least one item"
        )));
    }

    for item in items {
        if item.label.trim().is_empty() {
            return Err(AppError::Validation(
                "link target label cannot be empty".to_owned(),
            ));
        }
        validate_http_url(&item.url)?;
    }

    Ok(())
}

fn validate_http_url(url: &str) -> Result<()> {
    if url.starts_with("http://") || url.starts_with("https://") {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "only http/https URLs are supported: {url}"
        )))
    }
}

fn parse_blocks(markdown: &str) -> Vec<RichContentBlock> {
    let mut blocks = Vec::new();
    let mut paragraph_lines = Vec::new();
    let lines = markdown.lines().collect::<Vec<_>>();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();

        if trimmed.starts_with("```") {
            flush_paragraph(&mut paragraph_lines, &mut blocks);
            let language = trimmed.trim_start_matches("```").trim().to_owned();
            index += 1;
            let mut code_lines = Vec::new();
            while index < lines.len() && !lines[index].trim().starts_with("```") {
                code_lines.push(lines[index]);
                index += 1;
            }
            blocks.push(RichContentBlock::CodeBlock {
                code: code_lines.join("\n").trim_end().to_owned(),
                language: if language.is_empty() {
                    None
                } else {
                    Some(language)
                },
            });
            if index < lines.len() {
                index += 1;
            }
            continue;
        }

        if let Some((alt, url)) = parse_image_line(trimmed) {
            flush_paragraph(&mut paragraph_lines, &mut blocks);
            blocks.push(RichContentBlock::Image { url, alt });
            index += 1;
            continue;
        }

        if let Some(items) = collect_bullet_link_lines(&lines, &mut index) {
            flush_paragraph(&mut paragraph_lines, &mut blocks);
            blocks.push(RichContentBlock::LinkList { items });
            continue;
        }

        if let Some(items) = collect_button_link_lines(&lines, &mut index) {
            flush_paragraph(&mut paragraph_lines, &mut blocks);
            blocks.push(RichContentBlock::LinkButtons { items });
            continue;
        }

        paragraph_lines.push(line.to_owned());
        index += 1;
    }

    flush_paragraph(&mut paragraph_lines, &mut blocks);
    blocks
}

fn collect_bullet_link_lines(lines: &[&str], index: &mut usize) -> Option<Vec<LinkTarget>> {
    let mut cursor = *index;
    let mut items = Vec::new();

    while cursor < lines.len() {
        let trimmed = lines[cursor].trim();
        let Some(item) = parse_bullet_link_line(trimmed) else {
            break;
        };
        items.push(item);
        cursor += 1;
    }

    if items.is_empty() {
        None
    } else {
        *index = cursor;
        Some(items)
    }
}

fn collect_button_link_lines(lines: &[&str], index: &mut usize) -> Option<Vec<LinkTarget>> {
    let mut cursor = *index;
    let mut items = Vec::new();

    while cursor < lines.len() {
        let trimmed = lines[cursor].trim();
        let Some(item) = parse_standalone_link_line(trimmed) else {
            break;
        };
        items.push(item);
        cursor += 1;
    }

    if items.is_empty() {
        None
    } else {
        *index = cursor;
        Some(items)
    }
}

fn flush_paragraph(lines: &mut Vec<String>, blocks: &mut Vec<RichContentBlock>) {
    let text = lines.join("\n").trim().to_owned();
    lines.clear();
    if text.is_empty() {
        return;
    }
    blocks.push(RichContentBlock::FormattedText {
        text,
        format: TextFormat::Markdown,
    });
}

fn parse_image_line(line: &str) -> Option<(Option<String>, String)> {
    if let Some(inner) = line.strip_prefix("![") {
        let (alt, rest) = inner.split_once("](")?;
        let url = rest.strip_suffix(')')?.trim();
        if url.starts_with("http://") || url.starts_with("https://") {
            let alt = alt.trim();
            return Some((
                if alt.is_empty() {
                    None
                } else {
                    Some(alt.to_owned())
                },
                url.to_owned(),
            ));
        }
    }

    if is_image_url(line) {
        return Some((None, line.to_owned()));
    }

    None
}

fn parse_bullet_link_line(line: &str) -> Option<LinkTarget> {
    let candidate = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))?;
    parse_link_target(candidate.trim())
}

fn parse_standalone_link_line(line: &str) -> Option<LinkTarget> {
    parse_link_target(line)
}

fn parse_link_target(line: &str) -> Option<LinkTarget> {
    if let Some(inner) = line.strip_prefix('[') {
        let (label, rest) = inner.split_once("](")?;
        let url = rest.strip_suffix(')')?.trim();
        if url.starts_with("http://") || url.starts_with("https://") {
            return Some(LinkTarget {
                label: label.trim().to_owned(),
                url: url.to_owned(),
            });
        }
    }

    if line.starts_with("http://") || line.starts_with("https://") {
        return Some(LinkTarget {
            label: line.to_owned(),
            url: line.to_owned(),
        });
    }

    None
}

/// The line [`parse_link_target`] read; its label is still Markdown.
fn markdown_link(item: &LinkTarget) -> String {
    if item.label == item.url {
        item.url.clone()
    } else {
        format!("[{}]({})", item.label, item.url)
    }
}

pub fn render_blocks_as_plain_text(blocks: &[RichContentBlock]) -> String {
    blocks
        .iter()
        .map(render_plain_text_block)
        .filter(|block| !block.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn render_plain_text_block(block: &RichContentBlock) -> String {
    match block {
        RichContentBlock::FormattedText { text, format } => match format {
            TextFormat::PlainText => text.clone(),
            TextFormat::Markdown => markdown_to_plain_text(text),
        },
        RichContentBlock::CodeBlock { code, language } => {
            if let Some(language) = language {
                format!("```{language}\n{code}\n```")
            } else {
                format!("```\n{code}\n```")
            }
        }
        RichContentBlock::LinkList { items } => items
            .iter()
            .map(|item| format!("- {}: {}", item.label, item.url))
            .collect::<Vec<_>>()
            .join("\n"),
        RichContentBlock::Image { url, alt } => alt
            .as_ref()
            .map(|text| format!("{text}: {url}"))
            .unwrap_or_else(|| url.clone()),
        RichContentBlock::LinkButtons { items } => items
            .iter()
            .map(|item| format!("{}: {}", item.label, item.url))
            .collect::<Vec<_>>()
            .join(" | "),
        RichContentBlock::UiWidget { title, summary, .. } => {
            format!("{}\n{}", title.trim(), summary.trim())
        }
    }
}

pub fn source_link(label: &str, url: &str) -> String {
    let mut escaped = String::with_capacity(label.len());
    for c in label.chars() {
        if matches!(c, '\\' | '[' | ']' | '*' | '_' | '`' | '<' | '>' | '&') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    format!("[{escaped}]({url})")
}

pub fn has_markdown_link(markdown: &str, url: &str) -> bool {
    markdown.contains(url) && Parser::new(markdown).any(|event| {
        matches!(event, Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) if dest_url.as_ref() == url)
    })
}

fn markdown_to_plain_text(markdown: &str) -> String {
    let parser = Parser::new(markdown);
    let mut out = String::new();
    let mut link = None;

    for event in parser {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                link = Some((out.len(), dest_url));
            }
            Event::End(TagEnd::Link) => {
                if let Some((start, url)) = link.take() {
                    if url.strip_prefix("rushdino://source/").is_some_and(|id| {
                        id.len() == 64
                            && id
                                .bytes()
                                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                    }) {
                        let label = out.split_off(start);
                        out.push_str(&source_link(&label, &url));
                    } else if url.starts_with("https://") || url.starts_with("http://") {
                        let label = &out[start..];
                        if label.is_empty() {
                            out.push_str(&url);
                        } else if label != url.as_ref() {
                            out.push_str(" (");
                            out.push_str(&url);
                            out.push(')');
                        }
                    }
                }
            }
            Event::Text(text) | Event::Code(text) => out.push_str(&text),
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::Start(Tag::Item) => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                out.push_str("- ");
            }
            Event::End(TagEnd::Paragraph)
            | Event::End(TagEnd::Heading(_))
            | Event::End(TagEnd::BlockQuote(_))
            | Event::End(TagEnd::List(_))
            | Event::End(TagEnd::Item)
                if !out.ends_with('\n') =>
            {
                out.push('\n');
            }
            _ => {}
        }
    }

    out.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn is_image_url(url: &str) -> bool {
    let normalized = url.trim().to_ascii_lowercase();
    (normalized.starts_with("http://") || normalized.starts_with("https://"))
        && [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"]
            .iter()
            .any(|suffix| normalized.ends_with(suffix))
}

#[cfg(test)]
#[path = "rich_content_tests.rs"]
mod tests;
