//! Finds component blocks in a Markdown reply and parses their JSX-like markup,
//! repairing what a model may leave half-written.
use std::collections::BTreeMap;

use super::{
    catalog, expr::parse_expression, Diagnostics, UiExpr, UiNode, MAX_UI_ELEMENT_DEPTH,
    MAX_UI_NODES,
};

pub(crate) enum RawSegment {
    Markdown(String),
    Ui(Vec<UiNode>),
}

/// Splits a reply into Markdown and component segments, or `None` when no line
/// outside a code fence starts with a known component tag.
pub(crate) fn split(markdown: &str, diagnostics: &mut Diagnostics) -> Option<Vec<RawSegment>> {
    let mut segments = Vec::new();
    let mut markdown_start = 0;
    let mut line_start = 0;
    let mut fence: Option<&str> = None;
    let mut nodes_left = MAX_UI_NODES;
    let mut found = false;
    while line_start < markdown.len() {
        let line_end = markdown[line_start..]
            .find('\n')
            .map_or(markdown.len(), |offset| line_start + offset + 1);
        let line = &markdown[line_start..line_end];
        let trimmed = line.trim_start();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
        } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(&trimmed[..3]);
        } else if starts_component(trimmed) {
            found = true;
            let tag_start = line_start + (line.len() - trimmed.len());
            push_markdown(&mut segments, &markdown[markdown_start..line_start]);
            let mut parser = MarkupParser {
                source: markdown,
                position: tag_start,
                nodes_left,
                diagnostics,
            };
            let nodes = parser.top_level();
            nodes_left = parser.nodes_left;
            let end = parser.position;
            segments.push(RawSegment::Ui(nodes));
            // The rest of the line after the last tag, if any, is Markdown again.
            markdown_start = end;
            line_start = end;
            continue;
        }
        line_start = line_end;
    }
    if !found {
        return None;
    }
    push_markdown(&mut segments, &markdown[markdown_start..]);
    Some(segments)
}

fn push_markdown(segments: &mut Vec<RawSegment>, text: &str) {
    let text = text.trim_matches('\n');
    if !text.trim().is_empty() {
        segments.push(RawSegment::Markdown(text.to_owned()));
    }
}

fn starts_component(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('<') else {
        return false;
    };
    let name_len = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let after = rest[name_len..].chars().next();
    catalog::is_component(&rest[..name_len])
        && after.is_none_or(|c| c.is_whitespace() || c == '/' || c == '>')
}

struct MarkupParser<'a, 'd> {
    source: &'a str,
    position: usize,
    nodes_left: usize,
    diagnostics: &'d mut Diagnostics,
}

impl<'a> MarkupParser<'a, '_> {
    fn rest(&self) -> &'a str {
        &self.source[self.position..]
    }

    fn skip_whitespace(&mut self) {
        let rest = self.rest();
        self.position += rest.len() - rest.trim_start().len();
    }

    /// Consecutive top-level elements, separated only by whitespace.
    fn top_level(&mut self) -> Vec<UiNode> {
        let mut nodes = Vec::new();
        loop {
            let before = self.position;
            self.skip_whitespace();
            if !starts_component(self.rest()) {
                self.position = before;
                break;
            }
            if let Some(node) = self.element(&[]) {
                nodes.push(node);
            }
        }
        // Keep the line break after the block out of the following Markdown.
        let rest = self.rest();
        let horizontal = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if rest[horizontal..].starts_with('\n') {
            self.position += horizontal + 1;
        }
        nodes
    }

    fn name(&mut self) -> String {
        let rest = self.rest();
        let len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'))
            .unwrap_or(rest.len());
        let name = rest[..len].to_owned();
        self.position += len;
        name
    }

    /// Parses an element at `<`. Returns `None` for one that is dropped.
    fn element(&mut self, ancestors: &[String]) -> Option<UiNode> {
        self.position += 1;
        let component = self.name();
        let props = self.attributes(&component);
        let self_closing = self.close_start_tag();
        let mut children = Vec::new();
        if !self_closing {
            let mut path = ancestors.to_vec();
            path.push(component.clone());
            children = self.children(&path);
        }
        let known = catalog::is_component(&component);
        if !known {
            self.diagnostics.push(
                "unknown_component",
                format!("dropped unknown component <{component}>"),
            );
            return None;
        }
        if ancestors.len() >= MAX_UI_ELEMENT_DEPTH {
            self.diagnostics.push(
                "limit",
                format!("dropped <{component}> nested deeper than {MAX_UI_ELEMENT_DEPTH}"),
            );
            return None;
        }
        if self.nodes_left == 0 {
            self.diagnostics.push(
                "limit",
                format!("dropped <{component}> past {MAX_UI_NODES} nodes"),
            );
            return None;
        }
        self.nodes_left -= 1;
        Some(UiNode::Element {
            component,
            props,
            children,
        })
    }

    fn attributes(&mut self, component: &str) -> BTreeMap<String, UiExpr> {
        let mut props = BTreeMap::new();
        loop {
            self.skip_whitespace();
            let Some(next) = self.rest().chars().next() else {
                return props;
            };
            if next == '>' || self.rest().starts_with("/>") {
                return props;
            }
            if !(next.is_ascii_alphabetic() || next == '_') {
                self.diagnostics.push(
                    "invalid_markup",
                    format!("skipped {next:?} in <{component}>"),
                );
                self.position += next.len_utf8();
                continue;
            }
            let name = self.name();
            self.skip_whitespace();
            let value = if self.rest().starts_with('=') {
                self.position += 1;
                self.skip_whitespace();
                self.attribute_value(component, &name)
            } else {
                Some(UiExpr::lit(true))
            };
            if let Some(value) = value {
                props.insert(name, value);
            }
        }
    }

    fn attribute_value(&mut self, component: &str, name: &str) -> Option<UiExpr> {
        let quote = self.rest().chars().next()?;
        if quote == '"' || quote == '\'' {
            self.position += 1;
            let mut text = String::new();
            let mut chars = self.rest().char_indices();
            while let Some((offset, c)) = chars.next() {
                if c == quote {
                    self.position += offset + 1;
                    return Some(UiExpr::lit(decode_entities(&text)));
                }
                if c == '\\' {
                    if let Some((_, escaped)) = chars.next() {
                        text.push(escaped);
                        continue;
                    }
                }
                text.push(c);
            }
            self.position = self.source.len();
            self.diagnostics.push(
                "invalid_markup",
                format!("unterminated {name} value in <{component}>"),
            );
            return None;
        }
        if quote == '{' {
            let (source, end) = balanced_braces(self.rest());
            self.position += end;
            return match parse_expression(source) {
                Ok(expr) => Some(expr),
                Err(error) => {
                    self.diagnostics.push(
                        "invalid_expression",
                        format!("dropped {name} on <{component}>: {error}"),
                    );
                    None
                }
            };
        }
        // An unquoted value runs to the next whitespace or tag end.
        let rest = self.rest();
        let len = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        let text = rest[..len].to_owned();
        self.position += len;
        Some(UiExpr::lit(text))
    }

    /// Consumes `>` or `/>`; a tag cut off by the end of the reply closes itself.
    fn close_start_tag(&mut self) -> bool {
        if self.rest().starts_with("/>") {
            self.position += 2;
            true
        } else if self.rest().starts_with('>') {
            self.position += 1;
            false
        } else {
            self.diagnostics
                .push("unclosed", "closed a tag cut off at the end of the reply");
            true
        }
    }

    fn children(&mut self, path: &[String]) -> Vec<UiNode> {
        let mut children = Vec::new();
        let mut text = String::new();
        let mut parts = Vec::new();
        let current = path.last().cloned().unwrap_or_default();
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                self.diagnostics.push(
                    "unclosed",
                    format!("closed <{current}> at the end of the reply"),
                );
                break;
            }
            if let Some(after) = rest.strip_prefix("</") {
                let len = after
                    .find(|c: char| {
                        !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
                    })
                    .unwrap_or(after.len());
                let name = &after[..len];
                if name == current {
                    self.position += 2 + len;
                    self.skip_to_tag_end();
                    break;
                }
                if path.iter().any(|ancestor| ancestor == name) {
                    self.diagnostics
                        .push("unclosed", format!("closed <{current}> before </{name}>"));
                    break;
                }
                self.diagnostics
                    .push("invalid_markup", format!("skipped stray </{name}>"));
                self.position += 2 + len;
                self.skip_to_tag_end();
                continue;
            }
            if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                flush_text(&mut text, &mut parts, &mut children);
                if let Some(node) = self.element(path) {
                    children.push(node);
                }
                continue;
            }
            if rest.starts_with('{') {
                let (source, end) = balanced_braces(rest);
                self.position += end;
                let source = source.trim();
                if source.starts_with("/*") && source.ends_with("*/") {
                    continue;
                }
                match parse_expression(source) {
                    Ok(expr) => {
                        push_text(&mut text, &mut parts);
                        parts.push(expr);
                    }
                    Err(error) => self.diagnostics.push(
                        "invalid_expression",
                        format!("dropped text expression in <{current}>: {error}"),
                    ),
                }
                continue;
            }
            let first = rest.chars().next().map_or(1, char::len_utf8);
            let len = rest[first..]
                .find(['<', '{'])
                .map_or(rest.len(), |offset| offset + first);
            text.push_str(&rest[..len]);
            self.position += len;
        }
        flush_text(&mut text, &mut parts, &mut children);
        trim_edges(&mut children);
        children
    }

    fn skip_to_tag_end(&mut self) {
        let rest = self.rest();
        self.position += rest.find('>').map_or(rest.len(), |offset| offset + 1);
    }
}

/// Returns the source inside `{…}` starting at `text`, and the offset just past it.
fn balanced_braces(text: &str) -> (&str, usize) {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, c) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return (&text[1..offset], offset + 1);
                }
            }
            _ => {}
        }
    }
    (&text[1..], text.len())
}

/// A whitespace run that spans lines becomes one space; a run of only such
/// whitespace between components disappears.
fn normalize_text(text: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            run.push(c);
            continue;
        }
        if !run.is_empty() {
            out.push_str(if run.contains('\n') { " " } else { &run });
            run.clear();
        }
        out.push(c);
    }
    if !(run.is_empty() || out.is_empty() && run.contains('\n')) {
        out.push_str(if run.contains('\n') { " " } else { &run });
    }
    decode_entities(&out)
}

fn push_text(text: &mut String, parts: &mut Vec<UiExpr>) {
    let normalized = normalize_text(text);
    text.clear();
    if !normalized.is_empty() {
        parts.push(UiExpr::lit(normalized));
    }
}

/// Trims the outer edges of an element's text, as a line break there carries no space.
fn trim_edges(children: &mut Vec<UiNode>) {
    if let Some(UiNode::Text { parts }) = children.first_mut() {
        if let Some(UiExpr::Lit {
            value: serde_json::Value::String(text),
        }) = parts.first_mut()
        {
            *text = text.trim_start().to_owned();
        }
    }
    if let Some(UiNode::Text { parts }) = children.last_mut() {
        if let Some(UiExpr::Lit {
            value: serde_json::Value::String(text),
        }) = parts.last_mut()
        {
            *text = text.trim_end().to_owned();
        }
    }
    children.retain_mut(|child| match child {
        UiNode::Text { parts } => {
            parts.retain(|part| !matches!(part, UiExpr::Lit { value: serde_json::Value::String(text) } if text.is_empty()));
            !parts.is_empty()
        }
        UiNode::Element { .. } => true,
    });
}

fn flush_text(text: &mut String, parts: &mut Vec<UiExpr>, children: &mut Vec<UiNode>) {
    push_text(text, parts);
    if !parts.is_empty() {
        children.push(UiNode::Text {
            parts: std::mem::take(parts),
        });
    }
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}
