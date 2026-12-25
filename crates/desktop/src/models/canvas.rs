//! A canvas file (`*.canvas` bundle folder in a Space): its pages of SVG and HTML frames, the
//! frame model, and what a canvas window keeps while it is open.
//!
//! Frame markup is written by bots, so it is read by a small tokenizer that never runs it, never
//! recurses on the input, and stops at fixed bounds.

pub mod board;
pub mod cursors;
pub mod deck;
pub mod edit;
pub mod index;
pub mod markup;
pub mod parts;
pub mod shared;
pub mod vector;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::spaces::file_name;

/// A frame without a declared size.
pub const DEFAULT_FRAME_SIZE: FrameSize = FrameSize {
    width: 1440.0,
    height: 900.0,
};
/// Canvas units between two frames that have no place of their own.
pub const FRAME_GAP: f64 = 120.0;
/// The zoom levels the zoom chip steps through.
pub const ZOOM_LEVELS: [f64; 10] = [0.1, 0.25, 0.4, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0, 8.0];
pub const DEFAULT_ZOOM: f64 = 0.4;
/// Frames over this size are listed but never drawn.
pub const MAX_FRAME_BYTES: u64 = 1024 * 1024;
/// Layers below this depth are not listed.
pub const MAX_DEPTH: usize = 24;
/// At most this many layers are listed per frame.
pub const MAX_LAYERS: usize = 4000;
/// The tokenizer keeps at most this many elements, whatever the markup holds.
const MAX_ELEMENTS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameKind {
    #[default]
    Svg,
    Html,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasFrame {
    /// Relative to the Space folder: `App.canvas/<file>` or `App.canvas/<page>/<file>`.
    pub path: String,
    #[serde(default)]
    pub page: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: FrameKind,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasPage {
    /// The page's subfolder; empty for the root page `Frames`.
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub frames: Vec<CanvasFrame>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CanvasDetail {
    pub path: String,
    pub pages: Vec<CanvasPage>,
    /// Where the frames lie on the board.
    pub index: index::CanvasIndex,
    /// The order and the notes of its slides, when it is a deck.
    pub deck: Option<deck::Deck>,
}

impl CanvasDetail {
    /// The frames of `page` where they lie, or the slides of a deck in their order. `sizes` are
    /// those their files say, by path.
    pub fn placed(
        &self,
        page: &CanvasPage,
        sizes: &HashMap<String, FrameSize>,
    ) -> Vec<PlacedFrame> {
        let Some(deck) = &self.deck else {
            return index::layout_frames(&self.path, &page.frames, sizes, &self.index);
        };
        let slides = page.frames.iter().map(|frame| {
            // A drawing is as large as it says.
            let drawing = sizes
                .get(&frame.path)
                .filter(|_| frame.kind == FrameKind::Svg);
            PlacedFrame {
                frame: frame.clone(),
                x: 0.0,
                y: 0.0,
                size: drawing.copied().unwrap_or(deck.size),
            }
        });
        slides.collect()
    }

    /// Puts the slides of a deck in their order. One its list does not name, as it is about to
    /// go, stays behind the slide it followed.
    pub fn sort_slides(&mut self) {
        let Some(deck) = &self.deck else { return };
        for page in &mut self.pages {
            let mut before = None;
            let slides = std::mem::take(&mut page.frames).into_iter();
            let mut placed: Vec<_> = slides
                .map(|frame| {
                    before = deck.place(file_name(&frame.path)).or(before);
                    (before, frame)
                })
                .collect();
            placed.sort_by_key(|(place, _)| *place);
            page.frames = placed.into_iter().map(|(_, frame)| frame).collect();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSize {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    Frame,
    Group,
    Text,
    Image,
    Shape,
}

/// What an SVG element's own attributes declare, for the selection box.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerProps {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// Child indexes from the frame root, joined by dots: "0.2.1".
    pub id: String,
    /// The element's place among all of the frame's, which names it to the running board.
    pub node: usize,
    pub name: String,
    pub tag: String,
    /// The literal markup ID, when present, independent of the layer display name.
    pub element_id: Option<String>,
    pub kind: LayerKind,
    pub children: Vec<Layer>,
    pub props: LayerProps,
    /// The name comes from the markup's own `data-name`, `id` or `aria-label`, not its text.
    pub named: bool,
    /// Byte offsets in the markup: where the element starts, where its start tag ends, and
    /// where the element ends (after its end tag).
    pub span: Span,
}

/// Where an element sits in its frame's markup, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub open_end: usize,
    pub stop: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedFrame {
    pub size: FrameSize,
    pub layers: Vec<Layer>,
    /// The stylesheets and scripts it links.
    pub links: Vec<shared::Link>,
}

const SKIPPED: &[&str] = &[
    "script",
    "style",
    "meta",
    "link",
    "title",
    "head",
    "defs",
    "noscript",
    "template",
    "desc",
    "metadata",
    "lineargradient",
    "radialgradient",
    "clippath",
    "mask",
    "filter",
    "symbol",
    "br",
    "wbr",
];
const TEXT_TAGS: &[&str] = &[
    "text", "tspan", "h1", "h2", "h3", "h4", "h5", "h6", "p", "span", "a", "label", "strong", "em",
    "small", "li",
];
const IMAGE_TAGS: &[&str] = &["img", "image", "picture", "video", "canvas"];
const SHAPE_TAGS: &[&str] = &[
    "rect", "circle", "ellipse", "path", "line", "polyline", "polygon", "hr",
];
/// HTML elements whose text is not markup.
const RAW_TEXT: &[&str] = &[
    "script", "style", "textarea", "title", "xmp", "noscript", "template",
];
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

// ---- Tokenizer -------------------------------------------------------------------------------

/// One element, in document order; its descendants are the elements `index+1..end`.
#[derive(Debug, Default)]
pub(super) struct Element {
    pub(super) tag: String,
    attrs: Vec<(String, String)>,
    end: usize,
    in_svg: bool,
    pub(super) span: Span,
}

#[derive(Debug, Default)]
pub(super) struct Doc {
    pub(super) elements: Vec<Element>,
    /// Text in document order, with the element holding it (`None` at the top).
    text: Vec<(Option<usize>, String)>,
    /// The markup broke an XML rule (unclosed tag or element, mismatched end tag).
    broken: bool,
}

impl Doc {
    pub(super) fn attr(&self, ix: usize, name: &str) -> Option<&str> {
        self.elements[ix]
            .attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn children(&self, parent: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        let (start, end) = match parent {
            Some(p) => (p + 1, self.elements[p].end),
            None => (0, self.elements.len()),
        };
        let mut ix = start;
        std::iter::from_fn(move || {
            if ix >= end {
                return None;
            }
            let this = ix;
            ix = self.elements[this].end.max(this + 1);
            Some(this)
        })
    }

    fn find(&self, tag: &str) -> Option<usize> {
        self.elements.iter().position(|e| e.tag == tag)
    }

    /// The element's text with runs of white space folded, cut once `limit` characters are seen.
    fn text_content(&self, ix: usize, limit: usize) -> String {
        let end = self.elements[ix].end;
        let mut out = String::new();
        for (holder, text) in &self.text {
            if holder.is_some_and(|h| h >= ix && h < end) {
                out.push_str(text);
                if out.chars().count() > limit * 2 {
                    break;
                }
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

fn find_from(s: &str, from: usize, needle: &str) -> Option<usize> {
    s.get(from..)?.find(needle).map(|i| from + i)
}

/// Finds `</tag` case-insensitively from `from`.
fn find_close(s: &str, from: usize, tag: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let needle = tag.as_bytes();
    let mut i = from;
    while let Some(lt) = find_from(s, i, "</") {
        let start = lt + 2;
        if bytes.len() >= start + needle.len()
            && bytes[start..start + needle.len()].eq_ignore_ascii_case(needle)
        {
            return Some(lt);
        }
        i = start;
    }
    None
}

pub(super) fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let semi = rest.get(..12).unwrap_or(rest).find(';');
        let decoded = semi.and_then(|semi| {
            let name = &rest[1..semi];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => name.strip_prefix('#').and_then(|n| {
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => n.parse().ok(),
                    };
                    code.and_then(char::from_u32)
                }),
            };
            ch.map(|c| (c, semi))
        });
        match decoded {
            Some((c, semi)) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Reads the attributes of a start tag's inside (after the name, before `>`).
pub(crate) fn parse_attrs(inner: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() && attrs.len() < 64 {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if start == i {
            break;
        }
        let name = inner[start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                let vstart = i + 1;
                let vend = inner[vstart..]
                    .bytes()
                    .position(|b| b == quote)
                    .map_or(inner.len(), |p| vstart + p);
                value = decode_entities(&inner[vstart..vend]);
                i = (vend + 1).min(bytes.len());
            } else {
                let vstart = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = decode_entities(&inner[vstart..i]);
            }
        }
        if !attrs.iter().any(|(k, _): &(String, String)| *k == name) {
            attrs.push((name, value));
        }
    }
    attrs
}

/// The end of a tag that starts at `from` (the index of its `>`), skipping quoted values.
fn tag_end(s: &str, from: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in s.as_bytes()[from..].iter().enumerate() {
        match (quote, *b) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*b),
            (None, b'>') => return Some(from + i),
            _ => {}
        }
    }
    None
}

/// Tokenizes markup into a flat element list with an explicit stack: no recursion on the input.
pub(super) fn tokenize(src: &str, xml: bool) -> Doc {
    let mut doc = Doc::default();
    let mut stack: Vec<usize> = Vec::new();
    // Elements past `MAX_ELEMENTS` are not kept; their end tags are matched by this count.
    let mut dropped_open = 0usize;
    let mut i = 0;
    let close = |doc: &mut Doc, ix: usize, stop: usize| {
        doc.elements[ix].end = doc.elements.len();
        doc.elements[ix].span.stop = stop;
    };
    while i < src.len() {
        let Some(lt) = find_from(src, i, "<") else {
            doc.text
                .push((stack.last().copied(), decode_entities(&src[i..])));
            break;
        };
        if lt > i {
            doc.text
                .push((stack.last().copied(), decode_entities(&src[i..lt])));
        }
        let rest = &src[lt..];
        if rest.starts_with("<!--") {
            match find_from(src, lt + 4, "-->") {
                Some(end) => i = end + 3,
                None => {
                    doc.broken = true;
                    break;
                }
            }
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let end = find_from(src, lt + 9, "]]>");
            let text_end = end.unwrap_or(src.len());
            doc.text
                .push((stack.last().copied(), src[lt + 9..text_end].to_owned()));
            i = end.map_or(src.len(), |e| e + 3);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            match find_from(src, lt, ">") {
                Some(end) => i = end + 1,
                None => {
                    doc.broken = true;
                    break;
                }
            }
            continue;
        }
        if let Some(after) = rest.strip_prefix("</") {
            let Some(end) = find_from(src, lt, ">") else {
                doc.broken = true;
                break;
            };
            let name = after[..end - lt - 2].trim().to_ascii_lowercase();
            if dropped_open > 0 {
                dropped_open -= 1;
                i = end + 1;
                continue;
            }
            match stack.iter().rposition(|&e| doc.elements[e].tag == name) {
                Some(pos) => {
                    if xml && pos != stack.len() - 1 {
                        doc.broken = true;
                    }
                    let matched = stack[pos];
                    for e in stack.drain(pos..).rev().collect::<Vec<_>>() {
                        // Elements the end tag closes implicitly end where it starts.
                        close(&mut doc, e, if e == matched { end + 1 } else { lt });
                    }
                }
                None if xml => doc.broken = true,
                None => {}
            }
            i = end + 1;
            continue;
        }
        let name_len = rest[1..]
            .bytes()
            .take_while(|b| !b.is_ascii_whitespace() && *b != b'>' && *b != b'/')
            .count();
        if name_len == 0 || !rest.as_bytes()[1].is_ascii_alphabetic() {
            // A lone `<` is text in HTML and an error in XML.
            if xml {
                doc.broken = true;
                break;
            }
            doc.text.push((stack.last().copied(), "<".to_owned()));
            i = lt + 1;
            continue;
        }
        let Some(gt) = tag_end(src, lt + 1 + name_len) else {
            doc.broken = true;
            break;
        };
        let tag = rest[1..1 + name_len].to_ascii_lowercase();
        let inner = &src[lt + 1 + name_len..gt];
        let self_closing = inner.trim_end().ends_with('/');
        i = gt + 1;
        if doc.elements.len() >= MAX_ELEMENTS {
            if !self_closing && !VOID.contains(&tag.as_str()) {
                dropped_open += 1;
            }
            continue;
        }
        while !xml
            && let Some(&open) = stack.last()
            && !doc.elements[open].in_svg
            && ends_before(&doc.elements[open].tag, &tag)
        {
            stack.pop();
            close(&mut doc, open, lt);
        }
        let parent = stack.last().copied();
        let in_svg = tag == "svg" || xml || parent.is_some_and(|p| doc.elements[p].in_svg);
        let ix = doc.elements.len();
        let span = Span {
            start: lt,
            open_end: gt + 1,
            stop: gt + 1,
        };
        doc.elements.push(Element {
            tag: tag.clone(),
            attrs: parse_attrs(inner),
            end: ix + 1,
            in_svg,
            span,
        });
        if self_closing || (!in_svg && VOID.contains(&tag.as_str())) {
            continue;
        }
        if !xml && !in_svg && RAW_TEXT.contains(&tag.as_str()) {
            let end = find_close(src, i, &tag).unwrap_or(src.len());
            doc.text.push((Some(ix), src[i..end].to_owned()));
            i = find_from(src, end, ">").map_or(src.len(), |e| e + 1);
            doc.elements[ix].span.stop = i;
            continue;
        }
        stack.push(ix);
    }
    if xml && !stack.is_empty() {
        doc.broken = true;
    }
    for e in stack.into_iter().rev() {
        close(&mut doc, e, src.len());
    }
    doc
}

/// Whether HTML ends the open `open` element when `next` starts.
fn ends_before(open: &str, next: &str) -> bool {
    match open {
        "li" => next == "li",
        "dt" | "dd" => matches!(next, "dt" | "dd"),
        "td" | "th" => matches!(next, "td" | "th" | "tr" | "tbody" | "tfoot"),
        "tr" => matches!(next, "tr" | "tbody" | "tfoot"),
        "option" => matches!(next, "option" | "optgroup"),
        "p" => matches!(
            next,
            "p" | "div"
                | "ul"
                | "ol"
                | "dl"
                | "table"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "main"
                | "nav"
                | "aside"
                | "form"
                | "figure"
                | "blockquote"
                | "pre"
                | "hr"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
        ),
        _ => false,
    }
}

// ---- Frame model -----------------------------------------------------------------------------

/// The numeric prefix of a value, as JavaScript's `parseFloat` reads it ("620px" is 620).
fn num(value: Option<&str>) -> Option<f64> {
    let v = value?.trim();
    let b = v.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i == digits || &v[digits..i] == "." {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exp = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp {
            i = j;
        }
    }
    v[..i].parse::<f64>().ok().filter(|n| n.is_finite())
}

fn positive(value: Option<f64>) -> Option<f64> {
    value.filter(|v| *v > 0.0)
}

/// `"1280x800"` or `"1280 × 800"`.
fn meta_size(content: &str) -> Option<FrameSize> {
    let lower = content.trim().to_lowercase();
    let (w, h) = lower.split_once('x').or_else(|| lower.split_once('×'))?;
    let strict = |s: &str| {
        let s = s.trim();
        let ok = !s.is_empty()
            && s.split_once('.')
                .map_or(s.bytes().all(|b| b.is_ascii_digit()), |(a, b)| {
                    !a.is_empty()
                        && !b.is_empty()
                        && a.bytes().all(|c| c.is_ascii_digit())
                        && b.bytes().all(|c| c.is_ascii_digit())
                });
        if ok { positive(s.parse().ok()) } else { None }
    };
    Some(FrameSize {
        width: strict(w)?,
        height: strict(h)?,
    })
}

fn frame_size(doc: &Doc, svg_root: Option<usize>) -> FrameSize {
    if let Some(root) = svg_root.filter(|&r| doc.elements[r].tag == "svg") {
        let view_box: Vec<f64> = doc
            .attr(root, "viewbox")
            .unwrap_or("")
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap_or(f64::NAN))
            .collect();
        let vb = |i: usize| {
            if view_box.len() == 4 {
                positive(Some(view_box[i]))
            } else {
                None
            }
        };
        let side = |name: &str| {
            let raw = doc.attr(root, name).unwrap_or("");
            if raw.contains('%') {
                None
            } else {
                positive(num(Some(raw)))
            }
        };
        return FrameSize {
            width: side("width").or(vb(2)).unwrap_or(DEFAULT_FRAME_SIZE.width),
            height: side("height")
                .or(vb(3))
                .unwrap_or(DEFAULT_FRAME_SIZE.height),
        };
    }
    doc.elements
        .iter()
        .enumerate()
        .find(|(ix, e)| e.tag == "meta" && doc.attr(*ix, "name") == Some("frame-size"))
        .and_then(|(ix, _)| doc.attr(ix, "content"))
        .and_then(meta_size)
        .unwrap_or(DEFAULT_FRAME_SIZE)
}

fn layer_kind(tag: &str, has_children: bool) -> LayerKind {
    let text = TEXT_TAGS.contains(&tag);
    if text && !has_children {
        LayerKind::Text
    } else if IMAGE_TAGS.contains(&tag) {
        LayerKind::Image
    } else if SHAPE_TAGS.contains(&tag) {
        LayerKind::Shape
    } else if tag == "svg" {
        LayerKind::Frame
    } else if has_children {
        LayerKind::Group
    } else if text {
        LayerKind::Text
    } else {
        LayerKind::Shape
    }
}

/// The element's given name, if its markup names it.
fn given_name(doc: &Doc, ix: usize) -> Option<&str> {
    let named = doc
        .attr(ix, "data-name")
        .or_else(|| doc.attr(ix, "id"))
        .or_else(|| doc.attr(ix, "aria-label"));
    named.map(str::trim).filter(|n| !n.is_empty())
}

fn layer_name(doc: &Doc, ix: usize) -> String {
    if let Some(named) = given_name(doc, ix) {
        return named.to_owned();
    }
    let tag = &doc.elements[ix].tag;
    if TEXT_TAGS.contains(&tag.as_str()) {
        let text = doc.text_content(ix, 32);
        if !text.is_empty() {
            return if text.chars().count() > 32 {
                format!("{}…", text.chars().take(31).collect::<String>())
            } else {
                text
            };
        }
    }
    tag.clone()
}

fn svg_props(doc: &Doc, ix: usize) -> LayerProps {
    if !doc.elements[ix].in_svg {
        return LayerProps::default();
    }
    let attr = |name: &str| doc.attr(ix, name);
    let r = num(attr("r"));
    let rect = doc.elements[ix].tag == "rect";
    let rx = if doc.elements[ix].tag == "ellipse" {
        num(attr("rx"))
    } else {
        r
    };
    let ry = if doc.elements[ix].tag == "ellipse" {
        num(attr("ry"))
    } else {
        r
    };
    LayerProps {
        x: num(attr("x"))
            .or_else(|| rx.map(|r| num(attr("cx")).unwrap_or(0.0) - r))
            .or_else(|| (rect && attr("x").is_none()).then_some(0.0)),
        y: num(attr("y"))
            .or_else(|| ry.map(|r| num(attr("cy")).unwrap_or(0.0) - r))
            .or_else(|| (rect && attr("y").is_none()).then_some(0.0)),
        width: num(attr("width")).or(rx.map(|r| r * 2.0)),
        height: num(attr("height")).or(ry.map(|r| r * 2.0)),
    }
}

/// Layers under `parent`; recursion is bounded by `MAX_DEPTH`, not by the markup.
fn walk(
    doc: &Doc,
    parent: Option<usize>,
    prefix: &str,
    depth: usize,
    budget: &mut usize,
) -> Vec<Layer> {
    let mut layers = Vec::new();
    let mut index = 0;
    for ix in doc.children(parent) {
        if *budget == 0 {
            break;
        }
        let tag = &doc.elements[ix].tag;
        if SKIPPED.contains(&tag.as_str()) {
            continue;
        }
        *budget -= 1;
        let id = if prefix.is_empty() {
            index.to_string()
        } else {
            format!("{prefix}.{index}")
        };
        index += 1;
        let children = if depth < MAX_DEPTH {
            walk(doc, Some(ix), &id, depth + 1, budget)
        } else {
            Vec::new()
        };
        layers.push(Layer {
            node: ix,
            name: layer_name(doc, ix),
            element_id: doc
                .attr(ix, "id")
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            tag: tag.clone(),
            kind: layer_kind(tag, !children.is_empty()),
            props: svg_props(doc, ix),
            named: given_name(doc, ix).is_some(),
            span: doc.elements[ix].span,
            children,
            id,
        });
    }
    layers
}

/// Reads a frame's size and layers from its markup without running it.
pub fn parse_frame(content: &str, kind: FrameKind) -> ParsedFrame {
    let empty = ParsedFrame {
        size: DEFAULT_FRAME_SIZE,
        layers: Vec::new(),
        links: Vec::new(),
    };
    match kind {
        FrameKind::Svg => {
            let doc = tokenize(content, true);
            let Some(root) = doc.children(None).next().filter(|_| !doc.broken) else {
                return empty;
            };
            let mut budget = MAX_LAYERS;
            ParsedFrame {
                size: frame_size(&doc, Some(root)),
                layers: walk(&doc, Some(root), "", 0, &mut budget),
                links: Vec::new(),
            }
        }
        FrameKind::Html => {
            let doc = tokenize(content, false);
            let root = doc.find("body").or_else(|| doc.find("html"));
            let mut budget = MAX_LAYERS;
            ParsedFrame {
                size: frame_size(&doc, None),
                layers: walk(&doc, root, "", 0, &mut budget),
                links: shared::links(content, &doc),
            }
        }
    }
}

pub fn find_layer<'a>(layers: &'a [Layer], id: &str) -> Option<&'a Layer> {
    for layer in layers {
        if layer.id == id {
            return Some(layer);
        }
        if id.starts_with(&format!("{}.", layer.id))
            && let Some(found) = find_layer(&layer.children, id)
        {
            return Some(found);
        }
    }
    None
}

/// The layer of an element, given as its place in the frame and those of what it is in, from
/// the inside out: the first of them that is listed.
pub fn layer_at<'a>(layers: &'a [Layer], chain: &[usize]) -> Option<&'a Layer> {
    fn find(layers: &[Layer], node: usize) -> Option<&Layer> {
        let at = layers.partition_point(|layer| layer.node <= node);
        let layer = &layers[at.checked_sub(1)?];
        if layer.node == node {
            Some(layer)
        } else {
            find(&layer.children, node)
        }
    }
    chain.iter().find_map(|&node| find(layers, node))
}

fn layer_with_element_id<'a>(layers: &'a [Layer], element_id: &str) -> Option<&'a Layer> {
    layers.iter().find_map(|layer| {
        if layer.element_id.as_deref() == Some(element_id) {
            Some(layer)
        } else {
            layer_with_element_id(&layer.children, element_id)
        }
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlacedFrame {
    pub frame: CanvasFrame,
    pub x: f64,
    pub y: f64,
    pub size: FrameSize,
}

// ---- Page state ------------------------------------------------------------------------------

/// A frame's text, read once per (path, modified, bytes).
#[derive(Debug, Clone, PartialEq)]
pub enum FrameContent {
    Loading,
    /// Read and parsed; the drawing is kept in `CanvasState::images`.
    Ready {
        content: String,
        parsed: ParsedFrame,
    },
    Failed,
}

/// A prepared frame. Vector geometry can be painted at any zoom.
#[derive(Debug, Clone)]
pub enum FrameDrawing {
    Vector(std::sync::Arc<vector::VectorScene>),
    Bitmap(std::sync::Arc<gpui::Image>),
}

#[derive(Debug, Clone)]
pub enum FrameImage {
    PreparingVector,
    NeedsBitmap,
    Drawing,
    Ready(FrameDrawing),
    Failed(String),
}

/// The key a frame's content and image are cached under: a changed file reads again.
pub fn frame_key(frame: &CanvasFrame) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}",
        frame.path,
        frame.modified_at.as_deref().unwrap_or(""),
        frame.bytes
    )
}

/// What a canvas window keeps: the bundle's pages, each frame's text and drawing, and what is
/// picked.
#[derive(Debug, Clone, Default)]
pub struct CanvasState {
    pub detail: Option<CanvasDetail>,
    pub error: Option<String>,
    pub frames: HashMap<String, FrameContent>,
    pub images: HashMap<String, FrameImage>,
    /// Frames whose file changed, by path: the text read before the change (until the new text
    /// is read, to see what changed) and the drawing shown until the new one is drawn.
    pub previous: HashMap<String, String>,
    pub stale_images: HashMap<String, FrameDrawing>,
    /// A frame is being drawn; frames are drawn one at a time.
    pub drawing: bool,
    pub selected_page: Option<String>,
    /// The slide of a deck on the screen. The others wait for their turn.
    pub slide: Option<String>,
    pub selected_frame: Option<String>,
    /// Frames picked beside that one.
    pub more_frames: Vec<String>,
    pub selected_layer: Option<String>,
    pub zoom: f64,
}

/// The path part of a [`frame_key`].
pub fn key_path(key: &str) -> &str {
    key.split('\u{1f}').next().unwrap_or(key)
}

impl CanvasState {
    /// Takes a new read of the canvas. Frames no longer listed are dropped; a frame whose file
    /// changed keeps its old text and drawing aside until the new ones are ready. Returns the
    /// frames that appeared since the last read.
    pub fn apply_detail(&mut self, detail: CanvasDetail) -> Vec<String> {
        let listed: HashMap<&str, String> = detail
            .pages
            .iter()
            .flat_map(|p| p.frames.iter().map(|f| (f.path.as_str(), frame_key(f))))
            .collect();
        let changed = |key: &str| listed.get(key_path(key)).is_some_and(|now| now != key);
        for (key, content) in &self.frames {
            if let FrameContent::Ready { content, .. } = content
                && changed(key)
            {
                self.previous
                    .insert(key_path(key).to_owned(), content.clone());
            }
        }
        for (key, image) in &self.images {
            if let FrameImage::Ready(image) = image
                && changed(key)
            {
                self.stale_images
                    .insert(key_path(key).to_owned(), image.clone());
            }
        }
        self.frames
            .retain(|k, _| listed.get(key_path(k)) == Some(k));
        self.images
            .retain(|k, _| listed.get(key_path(k)) == Some(k));
        self.previous
            .retain(|path, _| listed.contains_key(path.as_str()));
        self.stale_images
            .retain(|path, _| listed.contains_key(path.as_str()));
        let added = match &self.detail {
            Some(old) => {
                let before: std::collections::HashSet<&str> = old
                    .pages
                    .iter()
                    .flat_map(|p| p.frames.iter().map(|f| f.path.as_str()))
                    .collect();
                let mut added: Vec<String> = listed
                    .keys()
                    .filter(|p| !before.contains(*p))
                    .map(|p| (*p).to_owned())
                    .collect();
                added.sort();
                added
            }
            None => Vec::new(),
        };
        let was = self.slide_number();
        self.detail = Some(detail);
        self.error = None;
        self.stay_on_a_slide(was);
        added
    }

    pub fn deck(&self) -> Option<&deck::Deck> {
        self.detail.as_ref()?.deck.as_ref()
    }

    /// The slides of the deck, in their order.
    pub fn slides(&self) -> &[CanvasFrame] {
        match self.page() {
            Some(page) if self.deck().is_some() => &page.frames,
            _ => &[],
        }
    }

    /// The place of the slide on the screen, from 0.
    pub fn slide_number(&self) -> Option<usize> {
        let slide = self.slide.as_ref()?;
        self.slides().iter().position(|one| one.path == *slide)
    }

    /// When the slide on the screen is gone, the one that has its place now is shown.
    pub fn stay_on_a_slide(&mut self, was: Option<usize>) {
        if self.slide_number().is_some() {
            return;
        }
        let slides = self.slides();
        let at = was.unwrap_or(0).min(slides.len().saturating_sub(1));
        self.slide = slides.get(at).map(|slide| slide.path.clone());
        if self.deck().is_some() {
            self.select_frame(self.slide.clone());
        }
    }

    pub fn zoom(&self) -> f64 {
        if self.zoom > 0.0 {
            self.zoom
        } else {
            DEFAULT_ZOOM
        }
    }

    /// The page shown: the picked one, else the first.
    pub fn page(&self) -> Option<&CanvasPage> {
        let pages = &self.detail.as_ref()?.pages;
        pages
            .iter()
            .find(|p| Some(&p.folder) == self.selected_page.as_ref())
            .or_else(|| pages.first())
    }

    pub fn parsed(&self, frame: &CanvasFrame) -> Option<&ParsedFrame> {
        match self.frames.get(&frame_key(frame)) {
            Some(FrameContent::Ready { parsed, .. }) => Some(parsed),
            _ => None,
        }
    }

    /// Resolve painted SVG geometry back to the editor outline in the frame's coordinate system.
    pub(crate) fn pick_layer(&self, key: &str, x: f64, y: f64) -> Option<String> {
        let FrameContent::Ready { content, parsed } = self.frames.get(key)? else {
            return None;
        };
        if let Some(FrameImage::Ready(FrameDrawing::Vector(scene))) = self.images.get(key) {
            let point = [
                (x / parsed.size.width) as f32 * scene.size[0],
                (y / parsed.size.height) as f32 * scene.size[1],
            ];
            match scene.hit(point) {
                vector::VectorHit::Named(id) => {
                    return layer_with_element_id(&parsed.layers, id).map(|layer| layer.id.clone());
                }
                vector::VectorHit::Miss => return None,
                vector::VectorHit::Unnamed => {}
            }
        }
        edit::hit_test(content, x, y)
    }

    pub(crate) fn selection_bounds(&self, frame: &CanvasFrame) -> Option<(f64, f64, f64, f64)> {
        let parsed = self.parsed(frame)?;
        let layer = find_layer(&parsed.layers, self.selected_layer.as_deref()?)?;
        if let Some(FrameImage::Ready(FrameDrawing::Vector(scene))) =
            self.images.get(&frame_key(frame))
            && let Some(id) = layer.element_id.as_deref()
            && let Some([x, y, width, height]) = scene.bounds_for_id(id)
        {
            let sx = parsed.size.width / f64::from(scene.size[0]);
            let sy = parsed.size.height / f64::from(scene.size[1]);
            return Some((
                f64::from(x) * sx,
                f64::from(y) * sy,
                f64::from(width) * sx,
                f64::from(height) * sy,
            ));
        }
        let b = &layer.props;
        Some((b.x?, b.y?, b.width?, b.height?))
    }

    /// The frames the board shows: of a deck the slide on the screen.
    pub fn on_board(&self) -> Vec<PlacedFrame> {
        let mut placed = self.placed();
        if self.deck().is_some() {
            placed.retain(|placed| self.slide.as_ref() == Some(&placed.frame.path));
        }
        placed
    }

    /// The page's frames placed on the canvas. Slides all lie at the same place.
    pub fn placed(&self) -> Vec<PlacedFrame> {
        let (Some(detail), Some(page)) = (&self.detail, self.page()) else {
            return Vec::new();
        };
        let sizes = page
            .frames
            .iter()
            .filter_map(|f| Some((f.path.clone(), self.parsed(f)?.size)))
            .collect();
        detail.placed(page, &sizes)
    }

    pub fn select_page(&mut self, folder: Option<String>) {
        self.selected_page = folder;
        self.select_frame(None);
    }

    /// Of a deck, the picked slide is the one on the screen.
    pub fn select_frame(&mut self, path: Option<String>) {
        if path.is_some() && self.deck().is_some() {
            self.slide.clone_from(&path);
        }
        self.selected_frame = path;
        self.selected_layer = None;
        self.more_frames.clear();
    }

    pub fn select_frames(&mut self, paths: Vec<String>) {
        let mut paths = paths.into_iter();
        self.select_frame(paths.next());
        self.more_frames = paths.collect();
    }

    pub fn select_layer(&mut self, path: &str, layer: &str) {
        self.select_frame(Some(path.to_owned()));
        self.selected_layer = Some(layer.to_owned());
    }

    /// Every picked frame of the shown page.
    pub fn picked_frames(&self) -> Vec<PlacedFrame> {
        let mut placed = self.placed();
        placed.retain(|placed| self.is_picked(&placed.frame.path));
        placed
    }

    pub fn is_picked(&self, path: &str) -> bool {
        self.selected_frame.as_deref() == Some(path)
            || self.more_frames.iter().any(|more| more == path)
    }

    /// The selection the team chat attaches: the picked layer, else the picked frame, by name.
    pub fn selection_label(&self) -> Option<String> {
        let path = self.selected_frame.as_ref()?;
        if !self.more_frames.is_empty() {
            return Some(format!("{} frames", self.more_frames.len() + 1));
        }
        let placed = self.placed().into_iter().find(|p| &p.frame.path == path)?;
        if let Some(layer) = self
            .selected_layer
            .as_ref()
            .and_then(|id| find_layer(&self.parsed(&placed.frame)?.layers, id))
        {
            return Some(layer.name.clone());
        }
        Some(placed.frame.name.clone())
    }
}

#[cfg(test)]
mod tests;
