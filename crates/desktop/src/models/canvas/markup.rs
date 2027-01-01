//! Edits of one element in a frame's markup, HTML or SVG. An element is named by its place in the
//! file; every byte outside the edit stays as it was written.
use std::ops::Range;

use serde::Deserialize;

use super::edit::ShapeKind;
use super::shared::is_class_name;
use super::{Doc, Element, FrameKind, SKIPPED, Span, decode_entities, tokenize};

/// The attribute that names an element to the board, while its frame runs.
pub const NODE_ATTR: &str = "data-rd";

const GONE: &str = "This element is no longer in the file.";

fn read(source: &str, kind: FrameKind) -> Doc {
    tokenize(source, kind == FrameKind::Svg)
}

fn span(source: &str, doc: &Doc, node: usize) -> Result<Span, String> {
    let element = doc.elements.get(node).ok_or(GONE)?;
    let Span {
        start,
        open_end,
        stop,
    } = element.span;
    let whole = start < open_end && open_end <= stop && stop <= source.len();
    if !whole || !source[start..open_end].ends_with('>') {
        return Err(GONE.into());
    }
    Ok(element.span)
}

/// The markup a frame runs: the file's, with each element named for the board. A drawing is put
/// in a page of its own, so both kinds run the same way.
pub fn running(source: &str, kind: FrameKind) -> String {
    let doc = read(source, kind);
    let mut out = String::new();
    if kind == FrameKind::Svg {
        out.push_str(
            "<!doctype html><meta charset=\"utf-8\"><style>html,body{margin:0;overflow:hidden}\
             body>svg{display:block}</style>",
        );
    }
    out.push_str(&named(source, &doc, 0));
    out
}

/// The markup with each element named by its place, counted from `first`.
pub(super) fn named(source: &str, doc: &Doc, first: usize) -> String {
    let mut out = String::with_capacity(source.len() + doc.elements.len() * 16);
    let mut from = 0;
    for (node, element) in doc.elements.iter().enumerate() {
        if element.tag == "html" || SKIPPED.contains(&element.tag.as_str()) {
            continue;
        }
        let name_end = element.span.start + 1 + element.tag.len();
        out.push_str(&source[from..name_end]);
        out.push_str(&format!(" {NODE_ATTR}=\"{}\"", first + node));
        from = name_end;
    }
    out.push_str(&source[from..]);
    out
}

/// What the `<meta>` called `name` says in a page.
pub fn meta(source: &str, name: &str) -> Option<String> {
    let doc = read(source, FrameKind::Html);
    (0..doc.elements.len())
        .filter(|ix| doc.elements[*ix].tag == "meta" && doc.attr(*ix, "name") == Some(name))
        .find_map(|ix| doc.attr(ix, "content").map(str::to_owned))
}

pub(in crate::models) struct Attribute {
    pub(in crate::models) name: String,
    /// The whole attribute, from its name to the end of its value.
    pub(in crate::models) whole: Range<usize>,
    /// The value without its quotes.
    pub(in crate::models) value: Option<Range<usize>>,
    quote: Option<char>,
}

/// The attributes of the start tag at `span`, as HTML reads them.
pub(in crate::models) fn attributes(source: &str, span: Span) -> Vec<Attribute> {
    let end = span.open_end - 1;
    let bytes = source.as_bytes();
    let space = |i: usize| bytes[i].is_ascii_whitespace();
    let mut i = span.start + 1;
    while i < end && !space(i) && bytes[i] != b'/' {
        i += 1;
    }
    let mut found = Vec::new();
    loop {
        while i < end && (space(i) || bytes[i] == b'/') {
            i += 1;
        }
        if i >= end {
            return found;
        }
        let start = i;
        i += 1;
        while i < end && !space(i) && !matches!(bytes[i], b'=' | b'/') {
            i += 1;
        }
        let name = source[start..i].to_ascii_lowercase();
        let name_end = i;
        while i < end && space(i) {
            i += 1;
        }
        if i >= end || bytes[i] != b'=' {
            i = name_end;
            found.push(Attribute {
                name,
                whole: start..name_end,
                value: None,
                quote: None,
            });
            continue;
        }
        i += 1;
        while i < end && space(i) {
            i += 1;
        }
        let quote = (i < end && matches!(bytes[i], b'"' | b'\'')).then(|| char::from(bytes[i]));
        let value = if let Some(quote) = quote {
            let from = i + 1;
            let to = source[from..end].find(quote).map_or(end, |at| from + at);
            i = (to + 1).min(end);
            from..to
        } else {
            let from = i;
            while i < end && !space(i) {
                i += 1;
            }
            from..i
        };
        found.push(Attribute {
            name,
            whole: start..i,
            value: Some(value),
            quote,
        });
    }
}

fn escaped(value: &str, quote: char) -> String {
    let value = value.replace('&', "&amp;").replace('<', "&lt;");
    if quote == '"' {
        value.replace('"', "&quot;")
    } else {
        value.replace('\'', "&#39;")
    }
}

fn spliced(source: &str, range: Range<usize>, with: &str) -> String {
    format!("{}{with}{}", &source[..range.start], &source[range.end..])
}

fn with_attribute(source: &str, span: Span, name: &str, value: Option<&str>) -> String {
    let found = attributes(source, span)
        .into_iter()
        .find(|attribute| attribute.name.eq_ignore_ascii_case(name));
    match (found, value) {
        (Some(found), Some(value)) => match (found.value, found.quote) {
            (Some(range), Some(quote)) => spliced(source, range, &escaped(value, quote)),
            _ => {
                let written = format!("{name}=\"{}\"", escaped(value, '"'));
                spliced(source, found.whole, &written)
            }
        },
        (Some(found), None) => {
            let before = source[..found.whole.start].trim_end().len();
            spliced(source, before..found.whole.end, "")
        }
        (None, Some(value)) => {
            let name_end = source[span.start..span.open_end]
                .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
                .map_or(span.open_end - 1, |at| span.start + at);
            let written = format!(" {name}=\"{}\"", escaped(value, '"'));
            spliced(source, name_end..name_end, &written)
        }
        (None, None) => source.to_owned(),
    }
}

/// The declarations of a `style` attribute, split where CSS ends one.
fn declarations(style: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut from, mut depth, mut quote, mut skip) = (0, 0usize, None, false);
    for (at, c) in style.char_indices() {
        if std::mem::take(&mut skip) {
            continue;
        }
        match (quote, c) {
            (_, '\\') => skip = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ';') if depth == 0 => {
                parts.push(&style[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&style[from..]);
    parts
}

fn property_of(declaration: &str) -> String {
    let name = declaration.split(':').next().unwrap_or_default();
    name.trim().to_ascii_lowercase()
}

/// `style` with each property set to its value, or taken out. A property also takes out the
/// longer ones it covers, such as `padding-left` for `padding`.
fn restyled(style: &str, changes: &[(String, Option<String>)]) -> String {
    let mut kept: Vec<String> = declarations(style)
        .into_iter()
        .filter(|declaration| !declaration.trim().is_empty())
        .map(|declaration| declaration.trim().to_owned())
        .collect();
    for (property, value) in changes {
        let written = value.as_ref().map(|value| format!("{property}: {value}"));
        let mut place = None;
        let mut at = 0;
        kept.retain(|declaration| {
            let name = property_of(declaration);
            let covered = name == *property
                || name
                    .strip_prefix(property.as_str())
                    .is_some_and(|rest| rest.starts_with('-'));
            if covered && name == *property {
                place = Some(at);
            }
            at += usize::from(!covered);
            !covered
        });
        if let Some(written) = written {
            kept.insert(place.unwrap_or(kept.len()).min(kept.len()), written);
        }
    }
    kept.join("; ")
}

/// Whether a value stays inside the declaration it is written to.
pub(super) fn is_one_value(value: &str) -> bool {
    let closed = value.matches('(').count() == value.matches(')').count()
        && value.matches('"').count().is_multiple_of(2)
        && value.matches('\'').count().is_multiple_of(2);
    closed
        && !value.trim().is_empty()
        && value.len() <= 2000
        && declarations(value).len() == 1
        && !value.contains(['{', '}', '<', '\\'])
        && !value.chars().any(char::is_control)
}

pub(super) fn is_property(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Sets CSS properties in the element's own `style`; `None` takes one out.
pub fn set_style(
    source: &str,
    kind: FrameKind,
    node: usize,
    changes: &[(String, Option<String>)],
) -> Result<String, String> {
    for (property, value) in changes {
        let fits = value.as_deref().is_none_or(is_one_value);
        if !is_property(property) || !fits {
            return Err(format!("This value does not fit {property}."));
        }
    }
    let doc = read(source, kind);
    let span = span(source, &doc, node)?;
    let style = restyled(doc.attr(node, "style").unwrap_or_default(), changes);
    Ok(with_attribute(
        source,
        span,
        "style",
        (!style.is_empty()).then_some(style.as_str()),
    ))
}

/// The markup without what the element itself says of these properties, which its class then says.
/// `None` when it says nothing of them.
pub fn without_style(
    source: &str,
    kind: FrameKind,
    node: usize,
    properties: &[String],
) -> Option<String> {
    let doc = read(source, kind);
    let style = doc.elements.get(node).and(doc.attr(node, "style"))?;
    let says = |property: &String| {
        declarations(style).into_iter().any(|declaration| {
            let rest = property_of(declaration);
            let rest = rest.strip_prefix(property.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
    };
    let said: Vec<_> = properties
        .iter()
        .filter(|property| says(property))
        .map(|property| (property.clone(), None))
        .collect();
    (!said.is_empty()).then(|| set_style(source, kind, node, &said).ok())?
}

/// Another class for an element in the place of some it has.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ClassEdit {
    #[serde(default)]
    pub add: Option<String>,
    #[serde(default)]
    pub drop: Vec<String>,
}

pub fn set_classes(
    source: &str,
    kind: FrameKind,
    node: usize,
    edit: &ClassEdit,
) -> Result<String, String> {
    if !edit.add.as_deref().is_none_or(is_class_name) {
        return Err("This is no name for a style.".into());
    }
    let doc = read(source, kind);
    let span = span(source, &doc, node)?;
    let had = doc.attr(node, "class").unwrap_or_default();
    let add = edit.add.as_deref();
    let mut kept: Vec<_> = had
        .split_whitespace()
        .filter(|name| Some(*name) == add || !edit.drop.iter().any(|drop| drop == name))
        .collect();
    if let Some(add) = add.filter(|add| !kept.contains(add)) {
        // Where the old one was, or first: that is where people look for it.
        let place = had
            .split_whitespace()
            .position(|name| edit.drop.iter().any(|d| d == name));
        kept.insert(place.unwrap_or(0).min(kept.len()), add);
    }
    let classes = kept.join(" ");
    let value = (!classes.is_empty()).then_some(classes.as_str());
    Ok(with_attribute(source, span, "class", value))
}

/// The attributes the board writes: where a drawing's shape is, and what it is filled with.
const ATTRIBUTES: &[&str] = &[
    "x",
    "y",
    "width",
    "height",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x1",
    "y1",
    "x2",
    "y2",
    "transform",
    "fill",
    "stroke",
    "stroke-width",
    "font-size",
    "font-weight",
    "opacity",
];

/// Sets one of a drawing's own attributes; `None` takes it out.
pub fn set_attribute(
    source: &str,
    kind: FrameKind,
    node: usize,
    name: &str,
    value: Option<&str>,
) -> Result<String, String> {
    if !ATTRIBUTES.contains(&name) || !value.is_none_or(is_one_value) {
        return Err(format!("This value does not fit {name}."));
    }
    let doc = read(source, kind);
    let span = span(source, &doc, node)?;
    Ok(with_attribute(source, span, name, value))
}

/// New text for an element, or for one stretch of it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct TextEdit {
    /// Which stretch of the element's own text, among those between its other elements. `None`
    /// is all of its text, when only line breaks are inside it.
    #[serde(default)]
    pub run: Option<usize>,
    /// What the frame showed before. Text one of its scripts wrote is not in the file.
    #[serde(default)]
    pub was: Option<String>,
    pub now: String,
    /// The element keeps its spaces and lines as they are written.
    #[serde(default)]
    pub pre: bool,
}

fn trimmed(source: &str, range: Range<usize>) -> Range<usize> {
    let inner = &source[range.clone()];
    let start = range.start + inner.len() - inner.trim_start().len();
    start..start + inner.trim().len()
}

/// Where the content of the element ends, before its end tag.
fn content_end(source: &str, doc: &Doc, node: usize) -> usize {
    let Element { tag, span, .. } = &doc.elements[node];
    let tail = source[span.open_end..span.stop].rfind("</");
    tail.map(|at| span.open_end + at)
        .filter(|&at| {
            let name = source[at + 2..span.stop].trim_end_matches('>').trim();
            name.eq_ignore_ascii_case(tag)
        })
        .unwrap_or(span.stop)
}

/// The element's text in the source, when it holds nothing else but line breaks.
fn text_range(source: &str, doc: &Doc, node: usize) -> Option<Range<usize>> {
    let element = doc.elements.get(node)?;
    let Span { open_end, stop, .. } = span(source, doc, node).ok()?;
    let only_breaks = (node + 1..element.end).all(|child| doc.elements[child].tag == "br");
    if !only_breaks || stop == open_end || SKIPPED.contains(&element.tag.as_str()) {
        return None;
    }
    let end = content_end(source, doc, node);
    (!source[open_end..end].contains("<!")).then(|| trimmed(source, open_end..end))
}

/// One stretch of the element's own text: they lie between the elements and comments inside it,
/// and empty ones do not count.
fn run_range(source: &str, doc: &Doc, node: usize, run: usize) -> Option<Range<usize>> {
    let Span { open_end, .. } = span(source, doc, node).ok()?;
    let end = content_end(source, doc, node);
    let mut stretches = Vec::new();
    let mut from = open_end;
    let children = doc
        .children(Some(node))
        .map(|child| doc.elements[child].span);
    for (start, stop) in children
        .map(|child| (child.start, child.stop))
        .chain([(end, end)])
    {
        while let Some(at) = source[from..start.max(from)].find("<!--") {
            stretches.push(from..from + at);
            let rest = &source[from + at..start];
            from += at + rest.find("-->").map_or(rest.len(), |close| close + 3);
        }
        stretches.push(from..start.max(from));
        from = stop.max(from);
    }
    stretches
        .into_iter()
        .map(|range| trimmed(source, range))
        .filter(|range| !range.is_empty())
        .nth(run)
}

/// The text of a piece of markup that holds only text and line breaks.
fn plain(markup: &str) -> String {
    let mut out = String::new();
    let mut rest = markup;
    while let Some(at) = rest.find('<') {
        out.push_str(&collapsed(&rest[..at]));
        out.push('\n');
        rest = rest[at..].find('>').map_or("", |end| &rest[at + end + 1..]);
    }
    out.push_str(&collapsed(rest));
    let lines: Vec<_> = out.split('\n').map(str::trim).collect();
    decode_entities(&lines.join("\n"))
}

/// Text as HTML shows it: any stretch of spaces and lines is one space.
fn collapsed(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !c.is_ascii_whitespace() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

/// The element's text, when it can be edited in place: no other element is inside it.
pub fn text(source: &str, kind: FrameKind, node: usize) -> Option<String> {
    let doc = read(source, kind);
    Some(plain(&source[text_range(source, &doc, node)?]))
}

pub fn set_text(
    source: &str,
    kind: FrameKind,
    node: usize,
    edit: &TextEdit,
) -> Result<String, String> {
    let doc = read(source, kind);
    let range = match edit.run {
        Some(run) => run_range(source, &doc, node, run),
        None => text_range(source, &doc, node),
    }
    .ok_or("This element holds other elements. Pick the text inside it.")?;
    let same = |a: &str, b: &str| a.split_whitespace().eq(b.split_whitespace());
    if let Some(was) = &edit.was
        && !same(was, &plain(&source[range.clone()]))
    {
        return Err("One of the frame's scripts writes this text. Ask a bot to change it.".into());
    }
    let clean: String = edit
        .now
        .trim_matches('\n')
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let safe = clean
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let written = match kind {
        FrameKind::Html if edit.pre => safe.replace('\u{a0}', "&nbsp;"),
        FrameKind::Html => safe.replace('\u{a0}', "&nbsp;").replace('\n', "<br>"),
        FrameKind::Svg => safe.replace('\n', " ").replace('\u{a0}', "&#160;"),
    };
    Ok(spliced(source, range, &written))
}

/// Takes the element out, with the line it leaves empty.
pub fn delete(source: &str, kind: FrameKind, node: usize) -> Result<String, String> {
    let doc = read(source, kind);
    let Span { start, stop, .. } = span(source, &doc, node)?;
    if matches!(doc.elements[node].tag.as_str(), "body" | "html")
        || (kind == FrameKind::Svg && node == 0)
    {
        return Err("This is the frame itself. Delete the frame instead.".into());
    }
    Ok(spliced(source, own_lines(source, start..stop), ""))
}

/// The range with the lines it lies on, when nothing else is on them.
fn own_lines(source: &str, range: Range<usize>) -> Range<usize> {
    let line = source[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let next = source[range.end..]
        .find('\n')
        .map_or(source.len(), |at| range.end + at + 1);
    let alone =
        source[line..range.start].trim().is_empty() && source[range.end..next].trim().is_empty();
    if alone { line..next } else { range }
}

/// Moves the element to stand right before another one, or right after it. Answers its new name
/// too.
pub fn reorder(
    source: &str,
    kind: FrameKind,
    node: usize,
    beside: usize,
    after: bool,
) -> Result<(String, usize), String> {
    let doc = read(source, kind);
    let moved = span(source, &doc, node)?;
    let other = span(source, &doc, beside)?;
    if moved.start < other.stop && other.start < moved.stop {
        return Err("An element cannot move into itself.".into());
    }
    let taken = own_lines(source, moved.start..moved.stop);
    let place = own_lines(source, other.start..other.stop);
    // Whole lines move as lines; an element that shares its line moves as it is.
    let lines = taken.start < moved.start || source[..taken.end].ends_with('\n');
    let placed_lines = place.start < other.start || source[..place.end].ends_with('\n');
    let (piece, at) = if lines && placed_lines {
        let at = if after { place.end } else { place.start };
        (&source[taken.clone()], at)
    } else {
        let at = if after { other.stop } else { other.start };
        (&source[moved.start..moved.stop], at)
    };
    let mut out = source.to_owned();
    if at <= taken.start {
        out.replace_range(taken.clone(), "");
        out.insert_str(at, piece);
    } else {
        out.insert_str(at, piece);
        out.replace_range(taken, "");
    }
    let (size, others) = (doc.elements[node].end - node, &doc.elements[beside]);
    let before = if after { others.end } else { beside };
    let name = if before > node { before - size } else { before };
    Ok((out, name))
}

/// Adds a shape or text to an HTML frame, on top of what is there.
pub fn add(source: &str, shape: ShapeKind, x: f64, y: f64) -> Result<(String, usize), String> {
    let doc = read(source, FrameKind::Html);
    let at = match doc.find("body") {
        Some(body) => content_end(source, &doc, body),
        None => source.len(),
    };
    let place = format!("position: absolute; left: {x}px; top: {y}px");
    let piece = match shape {
        ShapeKind::Rect => {
            format!(
                "<div style=\"{place}; width: 120px; height: 80px; background: #6c8cff\"></div>"
            )
        }
        ShapeKind::Ellipse => format!(
            "<div style=\"{place}; width: 120px; height: 80px; border-radius: 50%; \
             background: #6c8cff\"></div>"
        ),
        ShapeKind::Text => {
            format!("<div style=\"{place}; font-size: 16px; color: #222222\">Text</div>")
        }
    };
    let gap = if source[..at].ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let out = spliced(source, at..at, &format!("{gap}{piece}\n"));
    let start = at + gap.len();
    let node = read(&out, FrameKind::Html)
        .elements
        .iter()
        .position(|element| element.span.start == start)
        .ok_or("This frame cannot take another element.")?;
    Ok((out, node))
}

/// How many elements the board has names for. An edit that changes it renames the ones after.
pub fn count(source: &str, kind: FrameKind) -> usize {
    read(source, kind).elements.len()
}

/// Puts a copy of the element right after it.
pub fn duplicate(source: &str, kind: FrameKind, node: usize) -> Result<String, String> {
    let doc = read(source, kind);
    let Span { start, stop, .. } = span(source, &doc, node)?;
    if doc.elements[node].tag == "body" || (kind == FrameKind::Svg && node == 0) {
        return Err("This is the frame itself. Duplicate the frame instead.".into());
    }
    let line = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let indent = &source[line..start];
    let gap = if indent.trim().is_empty() && line > 0 {
        format!("\n{indent}")
    } else {
        String::new()
    };
    // Two elements must not share an ID.
    let open = Span {
        start: 0,
        open_end: doc.elements[node].span.open_end - start,
        stop: stop - start,
    };
    let copy = with_attribute(&source[start..stop], open, "id", None);
    Ok(spliced(source, stop..stop, &format!("{gap}{copy}")))
}

/// The lines the element takes in the file, counted from 1.
pub fn lines(source: &str, kind: FrameKind, node: usize) -> Option<(usize, usize)> {
    let doc = read(source, kind);
    let Span { start, stop, .. } = span(source, &doc, node).ok()?;
    let line = |at: usize| source[..at].bytes().filter(|b| *b == b'\n').count() + 1;
    Some((line(start), line(stop)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<!doctype html>\n<html><head><title>x</title><style>p{color:red}</style></head>\n<body class=home>\n  <h1 style=\"color: red; padding-left: 4px\">Xin <br>chào</h1>\n  <p hidden data-a='1'>One &amp; two</p>\n  <ul><li>a<li>b</ul>\n  <img src=\"a>b.png\">\n</body></html>";

    fn node(source: &str, kind: FrameKind, tag: &str) -> usize {
        read(source, kind).find(tag).unwrap()
    }

    fn style(name: &str, value: &str) -> (String, Option<String>) {
        (name.into(), Some(value.into()))
    }

    // Failure case: the board names a different element than the file holds, so an edit lands
    // on a neighbour.
    #[test]
    fn a_running_frame_names_each_element_by_its_place() {
        let run = running(PAGE, FrameKind::Html);
        let h1 = node(PAGE, FrameKind::Html, "h1");
        assert!(run.contains(&format!("<h1 data-rd=\"{h1}\" style=")));
        assert!(run.contains("<style>p{color:red}</style>"));
        let plain = regex_free(&run);
        assert_eq!(plain, PAGE);
        let svg = "<?xml version=\"1.0\"?><svg><rect x=\"1\"/></svg>";
        assert!(
            running(svg, FrameKind::Svg)
                .ends_with("<svg data-rd=\"0\"><rect data-rd=\"1\" x=\"1\"/></svg>")
        );
    }

    /// `text` without the names [`running`] put in.
    fn regex_free(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find(" data-rd=\"") {
            out.push_str(&rest[..at]);
            let after = &rest[at + 10..];
            rest = &after[after.find('"').unwrap() + 1..];
        }
        out + rest
    }

    #[test]
    fn a_style_changes_only_its_own_declaration() {
        let h1 = node(PAGE, FrameKind::Html, "h1");
        let set = |changes: &[(String, Option<String>)]| {
            set_style(PAGE, FrameKind::Html, h1, changes).unwrap()
        };
        let red = "style=\"color: red; padding-left: 4px\"";
        assert_eq!(
            set(&[style("color", "blue")]),
            PAGE.replace(red, "style=\"color: blue; padding-left: 4px\"")
        );
        assert_eq!(
            set(&[style("padding", "8px"), ("color".into(), None)]),
            PAGE.replace(red, "style=\"padding: 8px\"")
        );
        assert_eq!(
            set(&[style("font-family", "\"Inter\", serif")]),
            PAGE.replace(
                red,
                "style=\"color: red; padding-left: 4px; font-family: &quot;Inter&quot;, serif\""
            )
        );
        let none = [("color".into(), None), ("padding-left".into(), None)];
        assert_eq!(set(&none), PAGE.replace(&format!(" {red}"), ""));
        // Tags without a style, and one with an unquoted attribute.
        let p = node(PAGE, FrameKind::Html, "p");
        let styled = set_style(PAGE, FrameKind::Html, p, &[style("gap", "2px")]).unwrap();
        assert!(styled.contains("<p style=\"gap: 2px\" hidden data-a='1'>"));
        for bad in ["red; position: fixed", "url(", "", "a}b"] {
            let refused = set_style(PAGE, FrameKind::Html, p, &[style("color", bad)]);
            assert!(refused.is_err(), "{bad}");
        }
        let data = "<p style=\"background: url(data:image/png;base64,AA==); top: 1px\">x</p>";
        assert_eq!(
            set_style(data, FrameKind::Html, 0, &[style("top", "2px")]).unwrap(),
            data.replace("top: 1px", "top: 2px")
        );
    }

    #[test]
    fn text_is_written_where_it_was_and_never_as_markup() {
        let kind = FrameKind::Html;
        let (h1, p, ul) = (
            node(PAGE, kind, "h1"),
            node(PAGE, kind, "p"),
            node(PAGE, kind, "ul"),
        );
        let set = |source: &str, kind, node, now: &str| {
            let edit = TextEdit {
                now: now.into(),
                ..TextEdit::default()
            };
            set_text(source, kind, node, &edit)
        };
        assert_eq!(text(PAGE, kind, h1).as_deref(), Some("Xin\nchào"));
        assert_eq!(text(PAGE, kind, p).as_deref(), Some("One & two"));
        assert_eq!(text(PAGE, kind, ul), None);
        assert_eq!(
            set(PAGE, kind, p, "<b>5 > 3</b>\nok").unwrap(),
            PAGE.replace("One &amp; two", "&lt;b&gt;5 &gt; 3&lt;/b&gt;<br>ok")
        );
        assert!(set(PAGE, kind, ul, "x").is_err());
        // A list item without an end tag ends where the next one starts.
        let li = node(PAGE, kind, "li");
        assert_eq!(
            set(PAGE, kind, li, "first").unwrap(),
            PAGE.replace("<li>a", "<li>first")
        );
        let svg = "<svg><text x=\"1\">Hi</text></svg>";
        assert_eq!(
            set(svg, FrameKind::Svg, 1, "a\nb").unwrap(),
            svg.replace("Hi", "a b")
        );
    }

    // Failure case: text beside an icon or a bold word cannot be edited, or an edit lands on the
    // stretch before it.
    #[test]
    fn one_stretch_of_mixed_text_changes_alone() {
        let kind = FrameKind::Html;
        let source = "<p>\n  <!-- a --> <i></i> Save\n  <b>all</b> &amp; close<br>now</p>";
        let run = |run, was: &str, now: &str| {
            let edit = TextEdit {
                run: Some(run),
                was: Some(was.into()),
                now: now.into(),
                pre: false,
            };
            set_text(source, kind, 0, &edit)
        };
        assert_eq!(
            run(0, " Save ", "Keep").unwrap(),
            source.replace("Save", "Keep")
        );
        assert_eq!(
            run(1, "& close", "& go").unwrap(),
            source.replace("&amp; close", "&amp; go")
        );
        assert_eq!(
            run(2, "now", "later").unwrap(),
            source.replace("now", "later")
        );
        assert!(run(3, "", "x").is_err());
        assert!(run(0, "Saving…", "x").unwrap_err().contains("script"));
    }

    #[test]
    fn elements_change_places_with_their_lines() {
        let kind = FrameKind::Html;
        let list = "<ul>\n  <li>a</li>\n  <li>b</li>\n  <li>c</li>\n</ul>\n";
        let swapped = |order: [&str; 3]| {
            let items = order.map(|item| format!("  <li>{item}</li>\n"));
            format!("<ul>\n{}</ul>\n", items.concat())
        };
        let go = |node, beside, after| reorder(list, kind, node, beside, after).unwrap();
        assert_eq!(go(3, 1, false), (swapped(["c", "a", "b"]), 1));
        assert_eq!(go(1, 3, true), (swapped(["b", "c", "a"]), 3));
        assert_eq!(go(1, 2, true), (swapped(["b", "a", "c"]), 2));
        assert!(reorder(list, kind, 0, 1, true).is_err());
        assert_eq!(
            reorder("<p><b>1</b><i>2</i></p>", kind, 1, 2, true).unwrap(),
            ("<p><i>2</i><b>1</b></p>".into(), 2)
        );
    }

    #[test]
    fn a_shape_lands_on_top_of_a_page() {
        let (out, node) = add(PAGE, ShapeKind::Rect, 10.0, 20.5).unwrap();
        assert!(out.contains("\n<div style=\"position: absolute; left: 10px; top: 20.5px; "));
        assert!(out.ends_with("</div>\n</body></html>"));
        assert_eq!(read(&out, FrameKind::Html).elements[node].tag, "div");
        assert_eq!(
            count(&out, FrameKind::Html),
            count(PAGE, FrameKind::Html) + 1
        );
        assert_eq!(add("<p>x", ShapeKind::Text, 0.0, 0.0).unwrap().1, 1);
    }

    #[test]
    fn delete_duplicate_and_set_attribute_preserve_structure_and_enforce_allowlist() {
        let kind = FrameKind::Html;
        let p = node(PAGE, kind, "p");
        let line = "  <p hidden data-a='1'>One &amp; two</p>\n";
        assert_eq!(delete(PAGE, kind, p).unwrap(), PAGE.replace(line, ""));
        assert_eq!(
            duplicate(PAGE, kind, p).unwrap(),
            PAGE.replace(line, &format!("{line}{line}"))
        );
        assert!(delete(PAGE, kind, node(PAGE, kind, "body")).is_err());
        assert_eq!(
            duplicate("<b id=\"a\" x>1</b>", kind, 0).unwrap(),
            "<b id=\"a\" x>1</b><b x>1</b>"
        );
        assert_eq!(lines(PAGE, kind, p), Some((5, 5)));
        assert_eq!(
            set_attribute("<svg><rect/></svg>", FrameKind::Svg, 1, "x", Some("4")).unwrap(),
            "<svg><rect x=\"4\"/></svg>"
        );
        assert!(set_attribute(PAGE, kind, p, "onclick", Some("x")).is_err());
    }
}
