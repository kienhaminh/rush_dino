//! The Design Space page (docs/features/space-design.md): its wire shape, the frame model ported
//! from the web `frameModel.ts`, and the page's state.
//!
//! Frame markup is written by bots, so it is read by a small tokenizer that never runs it, never
//! recurses on the input, and stops at fixed bounds.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::space_build::ThreadMessages;
use super::space_pages::{Load, SentCount};

/// A frame without a declared size.
pub const DEFAULT_FRAME_SIZE: FrameSize = FrameSize { width: 1440.0, height: 900.0 };
/// Canvas units between two frames stacked on a page.
pub const FRAME_GAP: f64 = 120.0;
/// The zoom levels the inspector offers.
pub const ZOOM_LEVELS: [f64; 6] = [0.1, 0.25, 0.4, 0.5, 0.75, 1.0];
pub const DEFAULT_ZOOM: f64 = 0.4;
/// Frames over this size are listed but never drawn.
pub const MAX_FRAME_BYTES: u64 = 2 * 1024 * 1024;
/// Layers below this depth are not listed.
pub const MAX_DEPTH: usize = 6;
/// At most this many layers are listed per frame.
pub const MAX_LAYERS: usize = 400;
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
pub struct DesignFile {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub mission_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignFrame {
    /// Relative to the design file's folder: `<file>` or `<page>/<file>`.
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
pub struct DesignPage {
    /// The page's subfolder; empty for the root page `Frames`.
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub frames: Vec<DesignFrame>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignFileDetail {
    pub file: DesignFile,
    #[serde(default)]
    pub pages: Vec<DesignPage>,
    /// Why the folder cannot be read now (moved, removed, refused).
    #[serde(default)]
    pub folder_error: Option<String>,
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

/// What an SVG element's own attributes declare, for the inspector.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerProps {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub opacity: Option<f64>,
    pub radius: Option<f64>,
    pub fill: Option<String>,
    pub stroke: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// Child indexes from the frame root, joined by dots: "0.2.1".
    pub id: String,
    pub name: String,
    pub tag: String,
    pub kind: LayerKind,
    pub children: Vec<Layer>,
    pub props: LayerProps,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedFrame {
    pub size: FrameSize,
    pub layers: Vec<Layer>,
}

const SKIPPED: &[&str] = &[
    "script", "style", "meta", "link", "title", "head", "defs", "noscript", "template", "desc", "metadata",
    "lineargradient", "radialgradient", "clippath", "mask", "filter", "symbol", "br", "wbr",
];
const TEXT_TAGS: &[&str] = &["text", "tspan", "h1", "h2", "h3", "h4", "h5", "h6", "p", "span", "a", "label", "strong", "em", "small", "li"];
const IMAGE_TAGS: &[&str] = &["img", "image", "picture", "video", "canvas"];
const SHAPE_TAGS: &[&str] = &["rect", "circle", "ellipse", "path", "line", "polyline", "polygon", "hr"];
/// HTML elements whose text is not markup.
const RAW_TEXT: &[&str] = &["script", "style", "textarea", "title", "xmp", "noscript", "template"];
const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

// ---- Tokenizer -------------------------------------------------------------------------------

/// One element, in document order; its descendants are the elements `index+1..end`.
#[derive(Debug, Default)]
struct Element {
    tag: String,
    attrs: Vec<(String, String)>,
    end: usize,
    in_svg: bool,
}

#[derive(Debug, Default)]
struct Doc {
    elements: Vec<Element>,
    /// Text in document order, with the element holding it (`None` at the top).
    text: Vec<(Option<usize>, String)>,
    /// The markup broke an XML rule (unclosed tag or element, mismatched end tag).
    broken: bool,
}

impl Doc {
    fn attr(&self, ix: usize, name: &str) -> Option<&str> {
        self.elements[ix].attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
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
        if bytes.len() >= start + needle.len() && bytes[start..start + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(lt);
        }
        i = start;
    }
    None
}

fn decode_entities(raw: &str) -> String {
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
fn parse_attrs(inner: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() && attrs.len() < 64 {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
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
                let vend = inner[vstart..].bytes().position(|b| b == quote).map_or(inner.len(), |p| vstart + p);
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
fn tokenize(src: &str, xml: bool) -> Doc {
    let mut doc = Doc::default();
    let mut stack: Vec<usize> = Vec::new();
    // Elements past `MAX_ELEMENTS` are not kept; their end tags are matched by this count.
    let mut dropped_open = 0usize;
    let mut i = 0;
    let close = |doc: &mut Doc, ix: usize| doc.elements[ix].end = doc.elements.len();
    while i < src.len() {
        let Some(lt) = find_from(src, i, "<") else {
            doc.text.push((stack.last().copied(), decode_entities(&src[i..])));
            break;
        };
        if lt > i {
            doc.text.push((stack.last().copied(), decode_entities(&src[i..lt])));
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
            doc.text.push((stack.last().copied(), src[lt + 9..text_end].to_owned()));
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
                    for e in stack.drain(pos..).rev().collect::<Vec<_>>() {
                        close(&mut doc, e);
                    }
                }
                None if xml => doc.broken = true,
                None => {}
            }
            i = end + 1;
            continue;
        }
        let name_len = rest[1..].bytes().take_while(|b| !b.is_ascii_whitespace() && *b != b'>' && *b != b'/').count();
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
        let parent = stack.last().copied();
        let in_svg = tag == "svg" || xml || parent.is_some_and(|p| doc.elements[p].in_svg);
        let ix = doc.elements.len();
        doc.elements.push(Element { tag: tag.clone(), attrs: parse_attrs(inner), end: ix + 1, in_svg });
        if self_closing || (!in_svg && VOID.contains(&tag.as_str())) {
            continue;
        }
        if !xml && !in_svg && RAW_TEXT.contains(&tag.as_str()) {
            let end = find_close(src, i, &tag).unwrap_or(src.len());
            doc.text.push((Some(ix), src[i..end].to_owned()));
            i = find_from(src, end, ">").map_or(src.len(), |e| e + 1);
            continue;
        }
        stack.push(ix);
    }
    if xml && !stack.is_empty() {
        doc.broken = true;
    }
    for e in stack.into_iter().rev() {
        close(&mut doc, e);
    }
    doc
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
            && s.split_once('.').map_or(s.bytes().all(|b| b.is_ascii_digit()), |(a, b)| {
                !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit())
            });
        if ok { positive(s.parse().ok()) } else { None }
    };
    Some(FrameSize { width: strict(w)?, height: strict(h)? })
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
        let vb = |i: usize| if view_box.len() == 4 { positive(Some(view_box[i])) } else { None };
        let side = |name: &str| {
            let raw = doc.attr(root, name).unwrap_or("");
            if raw.contains('%') { None } else { positive(num(Some(raw))) }
        };
        return FrameSize {
            width: side("width").or(vb(2)).unwrap_or(DEFAULT_FRAME_SIZE.width),
            height: side("height").or(vb(3)).unwrap_or(DEFAULT_FRAME_SIZE.height),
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

fn layer_name(doc: &Doc, ix: usize) -> String {
    let named = doc.attr(ix, "data-name").or_else(|| doc.attr(ix, "id")).or_else(|| doc.attr(ix, "aria-label"));
    if let Some(named) = named.map(str::trim).filter(|n| !n.is_empty()) {
        return named.to_owned();
    }
    let tag = &doc.elements[ix].tag;
    if TEXT_TAGS.contains(&tag.as_str()) {
        let text = doc.text_content(ix, 32);
        if !text.is_empty() {
            return if text.chars().count() > 32 { format!("{}…", text.chars().take(31).collect::<String>()) } else { text };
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
    LayerProps {
        x: num(attr("x")).or_else(|| r.map(|r| num(attr("cx")).unwrap_or(0.0) - r)),
        y: num(attr("y")).or_else(|| r.map(|r| num(attr("cy")).unwrap_or(0.0) - r)),
        width: num(attr("width")).or(r.map(|r| r * 2.0)),
        height: num(attr("height")).or(r.map(|r| r * 2.0)),
        opacity: num(attr("opacity")),
        radius: num(attr("rx")),
        fill: attr("fill").map(str::to_owned),
        stroke: attr("stroke").map(str::to_owned),
    }
}

/// Layers under `parent`; recursion is bounded by `MAX_DEPTH`, not by the markup.
fn walk(doc: &Doc, parent: Option<usize>, prefix: &str, depth: usize, budget: &mut usize) -> Vec<Layer> {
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
        let id = if prefix.is_empty() { index.to_string() } else { format!("{prefix}.{index}") };
        index += 1;
        let children = if depth < MAX_DEPTH { walk(doc, Some(ix), &id, depth + 1, budget) } else { Vec::new() };
        layers.push(Layer {
            name: layer_name(doc, ix),
            tag: tag.clone(),
            kind: layer_kind(tag, !children.is_empty()),
            props: svg_props(doc, ix),
            children,
            id,
        });
    }
    layers
}

/// Reads a frame's size and layers from its markup without running it.
pub fn parse_frame(content: &str, kind: FrameKind) -> ParsedFrame {
    let empty = ParsedFrame { size: DEFAULT_FRAME_SIZE, layers: Vec::new() };
    match kind {
        FrameKind::Svg => {
            let doc = tokenize(content, true);
            let Some(root) = doc.children(None).next().filter(|_| !doc.broken) else {
                return empty;
            };
            let mut budget = MAX_LAYERS;
            ParsedFrame { size: frame_size(&doc, Some(root)), layers: walk(&doc, Some(root), "", 0, &mut budget) }
        }
        FrameKind::Html => {
            let doc = tokenize(content, false);
            let root = doc.find("body").or_else(|| doc.find("html"));
            let mut budget = MAX_LAYERS;
            ParsedFrame { size: frame_size(&doc, None), layers: walk(&doc, root, "", 0, &mut budget) }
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

#[derive(Debug, Clone, PartialEq)]
pub struct PlacedFrame {
    pub frame: DesignFrame,
    pub x: f64,
    pub y: f64,
    pub size: FrameSize,
}

/// Frames of one page stacked top to bottom, in canvas units.
pub fn layout_frames(frames: &[DesignFrame], sizes: &HashMap<String, FrameSize>) -> Vec<PlacedFrame> {
    let mut y = 0.0;
    frames
        .iter()
        .map(|frame| {
            let size = sizes.get(&frame.path).copied().unwrap_or(DEFAULT_FRAME_SIZE);
            let placed = PlacedFrame { frame: frame.clone(), x: 0.0, y, size };
            y += size.height + FRAME_GAP;
            placed
        })
        .collect()
}

/// Main's messages carry a `[Design file: …]` header line; the screen shows what the operator typed.
pub fn strip_design_header(content: &str) -> &str {
    if let Some(rest) = content.strip_prefix("[Design file: ")
        && let Some(nl) = rest.find('\n')
        && rest[..nl].ends_with(']')
        && let Some(body) = rest[nl..].strip_prefix("\n\n")
    {
        return body;
    }
    content
}

/// A tool name as a step label: `file_read` → "File read".
pub fn step_label(tool: &str) -> String {
    let words = tool.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => tool.to_owned(),
    }
}

// ---- Page state ------------------------------------------------------------------------------

/// A frame's text, read once per (path, modified, bytes).
#[derive(Debug, Clone, PartialEq)]
pub enum FrameContent {
    Loading,
    /// Read and parsed; the drawing is kept in `DesignPageData::images`.
    Ready { content: String, parsed: ParsedFrame },
    Failed,
}

/// A frame's drawing (docs: frames never run code in the app; see `frame_render`).
#[derive(Debug, Clone, PartialEq)]
pub enum FrameImage {
    Drawing,
    Ready(std::sync::Arc<gpui::Image>),
    Failed(String),
}

/// The key a frame's content and image are cached under: a changed file reads again.
pub fn frame_key(frame: &DesignFrame) -> String {
    format!("{}\u{1f}{}\u{1f}{}", frame.path, frame.modified_at.as_deref().unwrap_or(""), frame.bytes)
}

#[derive(Debug, Clone, Default)]
pub struct DesignPageData {
    pub files_loaded: bool,
    pub files_error: Option<String>,
    pub files: Vec<DesignFile>,
    /// The file picked in the file panel; `None` opens the first.
    pub file_id: Option<String>,
    pub detail: Load<DesignFileDetail>,
    pub frames: HashMap<String, FrameContent>,
    pub images: HashMap<String, FrameImage>,
    /// A frame is being drawn; frames are drawn one at a time.
    pub drawing: bool,
    pub selected_page: Option<String>,
    pub selected_frame: Option<String>,
    pub selected_layer: Option<String>,
    pub zoom: f64,
    pub thread: ThreadMessages,
    pub busy: bool,
    pub registering: bool,
    pub register_error: Option<String>,
    /// The last send that failed; shown in the chat only.
    pub send_error: Option<String>,
    pub sent: SentCount,
}

impl DesignPageData {
    pub fn active_file_id(&self) -> Option<String> {
        self.file_id.clone().or_else(|| self.files.first().map(|f| f.id.clone()))
    }

    pub fn zoom(&self) -> f64 {
        if self.zoom > 0.0 { self.zoom } else { DEFAULT_ZOOM }
    }

    /// The page shown: the picked one, else the first.
    pub fn page(&self) -> Option<&DesignPage> {
        let pages = &self.detail.ready()?.pages;
        pages.iter().find(|p| Some(&p.folder) == self.selected_page.as_ref()).or_else(|| pages.first())
    }

    pub fn parsed(&self, frame: &DesignFrame) -> Option<&ParsedFrame> {
        match self.frames.get(&frame_key(frame)) {
            Some(FrameContent::Ready { parsed, .. }) => Some(parsed),
            _ => None,
        }
    }

    /// The page's frames placed on the canvas.
    pub fn placed(&self) -> Vec<PlacedFrame> {
        let Some(page) = self.page() else {
            return Vec::new();
        };
        let sizes = page.frames.iter().filter_map(|f| Some((f.path.clone(), self.parsed(f)?.size))).collect();
        layout_frames(&page.frames, &sizes)
    }

    pub fn open_file(&mut self, id: &str) {
        if self.active_file_id().as_deref() != Some(id) {
            self.detail = Load::Loading;
            self.thread = ThreadMessages::default();
            self.frames.clear();
            self.images.clear();
            self.select_page(None);
            self.send_error = None;
        }
        self.file_id = Some(id.to_owned());
    }

    pub fn select_page(&mut self, folder: Option<String>) {
        self.selected_page = folder;
        self.selected_frame = None;
        self.selected_layer = None;
    }

    pub fn select_frame(&mut self, path: Option<String>) {
        self.selected_frame = path;
        self.selected_layer = None;
    }

    pub fn select_layer(&mut self, path: &str, layer: &str) {
        self.selected_frame = Some(path.to_owned());
        self.selected_layer = Some(layer.to_owned());
    }

    /// What the inspector shows: the picked layer's attributes, else the picked frame's place.
    pub fn target(&self) -> Option<(String, LayerProps)> {
        let path = self.selected_frame.as_ref()?;
        let placed = self.placed().into_iter().find(|p| &p.frame.path == path)?;
        if let Some(layer) = self.selected_layer.as_ref().and_then(|id| find_layer(&self.parsed(&placed.frame)?.layers, id)) {
            return Some((layer.name.clone(), layer.props.clone()));
        }
        Some((
            placed.frame.name.clone(),
            LayerProps { x: Some(placed.x), y: Some(placed.y), width: Some(placed.size.width), height: Some(placed.size.height), ..Default::default() },
        ))
    }

    /// Whether Main is working on this file's conversation.
    pub fn working(&self) -> bool {
        super::space_build::turn_active(self.thread.state.as_ref(), None)
    }

    pub fn send_finished(&mut self, error: Option<String>) {
        self.busy = false;
        match error {
            Some(err) => self.send_error = Some(err),
            None => {
                self.send_error = None;
                self.sent.accepted();
            }
        }
    }
}

#[cfg(test)]
#[path = "space_design_tests.rs"]
mod tests;
