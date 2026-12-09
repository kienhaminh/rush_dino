//! Conservative, byte-preserving edits to simple SVG elements.
use super::*;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rect,
    Text,
    Ellipse,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Property {
    X,
    Y,
    Width,
    Height,
    Fill,
    Name,
    Text,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError(pub &'static str);
impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for EditError {}
#[derive(Debug, Clone, PartialEq)]
pub struct EditableLayer {
    pub kind: ShapeKind,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub fill: Option<String>,
    pub name: String,
    pub text: Option<String>,
    pub geometry_editable: bool,
}

struct Attr {
    name: String,
    value: Range<usize>,
}
// Reject malformed, unquoted and duplicate attributes instead of guessing their extent.
fn attrs(src: &str, span: Span) -> Result<Vec<Attr>, EditError> {
    let tag = src
        .get(span.start..span.open_end)
        .ok_or(EditError("Invalid element span"))?;
    let b = tag.as_bytes();
    let mut i = 1;
    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'/' && b[i] != b'>' {
        i += 1;
    }
    let mut out: Vec<Attr> = Vec::new();
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] == b'>' || (b[i] == b'/' && b.get(i + 1) == Some(&b'>')) {
            break;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'/' | b'>') {
            i += 1;
        }
        if start == i {
            return Err(EditError("Malformed attribute"));
        }
        let name = &tag[start..i];
        if !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b':' | b'.'))
            || out.iter().any(|a| a.name == name)
        {
            return Err(EditError("Malformed or duplicate attribute"));
        }
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) != Some(&b'=') {
            return Err(EditError("Unquoted attribute"));
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let quote = *b.get(i).ok_or(EditError("Missing attribute value"))?;
        if quote != b'\'' && quote != b'"' {
            return Err(EditError("Unquoted attribute"));
        }
        i += 1;
        let value_start = i;
        while i < b.len() && b[i] != quote {
            i += 1;
        }
        if i == b.len() {
            return Err(EditError("Unclosed attribute"));
        }
        out.push(Attr {
            name: name.to_owned(),
            value: span.start + value_start..span.start + i,
        });
        i += 1;
        if i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'/' && b[i] != b'>' {
            return Err(EditError("Malformed attribute"));
        }
    }
    Ok(out)
}
fn raw<'a>(src: &'a str, attrs: &[Attr], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a.name == key)
        .map(|a| &src[a.value.clone()])
}
fn strict_number(value: Option<&str>, default: f64) -> Option<f64> {
    match value {
        None => Some(default),
        Some(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && n.abs() <= 1_000_000.0),
    }
}
fn kind(tag: &str) -> Result<ShapeKind, EditError> {
    match tag {
        "rect" => Ok(ShapeKind::Rect),
        "text" => Ok(ShapeKind::Text),
        "ellipse" => Ok(ShapeKind::Ellipse),
        _ => Err(EditError("Unsupported layer")),
    }
}
fn document(src: &str) -> Result<Doc, EditError> {
    if src.len() > MAX_FRAME_BYTES as usize || src.contains("<!DOCTYPE") || src.contains("<!ENTITY")
    {
        return Err(EditError("Unsupported or oversized SVG"));
    }
    let doc = tokenize(src, true);
    if doc.broken
        || doc.elements.len() >= MAX_ELEMENTS
        || doc.children(None).count() != 1
        || doc.elements.first().is_none_or(|e| e.tag != "svg")
    {
        return Err(EditError("Invalid SVG"));
    }
    // Check every tag so malformed markup cannot make the permissive tokenizer misidentify spans.
    for e in &doc.elements {
        attrs(src, e.span)?;
    }
    Ok(doc)
}
fn target<'a>(src: &str, id: &str, doc: &'a Doc) -> Result<(&'a Element, Layer), EditError> {
    let parsed = parse_frame(src, FrameKind::Svg);
    let layer = find_layer(&parsed.layers, id)
        .ok_or(EditError("Layer no longer exists"))?
        .clone();
    let e = doc
        .elements
        .iter()
        .find(|e| e.span == layer.span)
        .ok_or(EditError("Layer no longer exists"))?;
    kind(&e.tag)?;
    Ok((e, layer))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Geometry {
    Plain,
    Clipped,
    Unknown,
}

fn geometry_kind(src: &str, doc: &Doc, e: &Element) -> Geometry {
    if doc.elements.iter().any(|e| {
        matches!(
            e.tag.as_str(),
            "style" | "animate" | "animatetransform" | "animatemotion" | "set"
        )
    }) {
        return Geometry::Unknown;
    }
    let mut result = Geometry::Plain;
    for a in doc
        .elements
        .iter()
        .filter(|a| a.span.start <= e.span.start && a.span.stop >= e.span.stop)
    {
        let Ok(at) = attrs(src, a.span) else {
            return Geometry::Unknown;
        };
        if [
            "transform",
            "style",
            "class",
            "filter",
            "display",
            "visibility",
            "opacity",
            "fill-opacity",
            "pointer-events",
        ]
        .iter()
        .any(|k| raw(src, &at, k).is_some())
        {
            return Geometry::Unknown;
        }
        // Clipping can only remove paint. A point outside the original shape is still a miss.
        if raw(src, &at, "clip-path").is_some() || raw(src, &at, "mask").is_some() {
            result = Geometry::Clipped;
        }
        if a.tag == "svg" {
            if a.span.start != doc.elements[0].span.start {
                return Geometry::Unknown;
            }
            if let Some(vb) = raw(src, &at, "viewBox") {
                let n: Vec<_> = vb
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter(|s| !s.is_empty())
                    .map(|s| s.parse::<f64>().unwrap_or(f64::NAN))
                    .collect();
                let size = frame_size(doc, Some(0));
                if n.len() != 4 || n != [0.0, 0.0, size.width, size.height] {
                    return Geometry::Unknown;
                }
            }
        }
    }
    result
}
fn geometry(src: &str, a: &[Attr], k: ShapeKind) -> Option<(f64, f64, Option<f64>, Option<f64>)> {
    match k {
        ShapeKind::Rect => {
            let x = strict_number(raw(src, a, "x"), 0.0)?;
            let y = strict_number(raw(src, a, "y"), 0.0)?;
            let w = strict_number(raw(src, a, "width"), 0.0)?;
            let h = strict_number(raw(src, a, "height"), 0.0)?;
            if w < 0.0 || h < 0.0 {
                return None;
            }
            Some((x, y, Some(w), Some(h)))
        }
        ShapeKind::Ellipse => {
            let cx = strict_number(raw(src, a, "cx"), 0.0)?;
            let cy = strict_number(raw(src, a, "cy"), 0.0)?;
            let rx = strict_number(raw(src, a, "rx"), 0.0)?;
            let ry = strict_number(raw(src, a, "ry"), 0.0)?;
            if rx < 0.0 || ry < 0.0 {
                return None;
            }
            Some((cx - rx, cy - ry, Some(rx * 2.0), Some(ry * 2.0)))
        }
        ShapeKind::Text => Some((
            strict_number(raw(src, a, "x"), 0.0)?,
            strict_number(raw(src, a, "y"), 0.0)?,
            None,
            None,
        )),
    }
}
pub fn inspect(src: &str, id: &str) -> Result<EditableLayer, EditError> {
    let doc = document(src)?;
    let (e, layer) = target(src, id, &doc)?;
    let k = kind(&e.tag)?;
    let a = attrs(src, e.span)?;
    let geom = geometry(src, &a, k);
    let safe = geometry_kind(src, &doc, e) == Geometry::Plain && geom.is_some();
    let text = if k == ShapeKind::Text
        && e.end
            == doc
                .elements
                .iter()
                .position(|x| x.span == e.span)
                .unwrap_or(0)
                + 1
        && e.span.stop > e.span.open_end
    {
        let body = &src[e.span.open_end..e.span.stop];
        body.rfind("</").and_then(|i| {
            let s = &body[..i];
            if s.contains('<') {
                None
            } else {
                Some(decode_entities(s))
            }
        })
    } else {
        None
    };
    Ok(EditableLayer {
        kind: k,
        x: geom.map(|g| g.0),
        y: geom.map(|g| g.1),
        width: geom.and_then(|g| g.2),
        height: geom.and_then(|g| g.3),
        fill: raw(src, &a, "fill").map(decode_entities),
        name: layer.name,
        text,
        geometry_editable: safe,
    })
}
fn escaped(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn replace_attr(src: &str, span: Span, key: &str, value: &str) -> Result<String, EditError> {
    let a = attrs(src, span)?;
    let mut result = src.to_owned();
    if let Some(attr) = a.iter().find(|a| a.name == key) {
        result.replace_range(attr.value.clone(), &escaped(value));
    } else {
        let tag = &src[span.start..span.open_end];
        let end = tag.len() - 1;
        let before = tag[..end].trim_end();
        let offset = if before.ends_with('/') {
            span.start + before.len() - 1
        } else {
            span.start + end
        };
        result.insert_str(offset, &format!(" {key}=\"{}\"", escaped(value)));
    }
    Ok(result)
}
fn valid_text(s: &str) -> bool {
    s.len() <= 4096
        && s.chars().all(|c| {
            matches!(c, '\n' | '\r' | '\t') || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}')
        })
}
pub fn set_property(
    src: &str,
    id: &str,
    property: Property,
    value: &str,
) -> Result<String, EditError> {
    if !valid_text(value) {
        return Err(EditError("Invalid or oversized value"));
    }
    let doc = document(src)?;
    let (e, _) = target(src, id, &doc)?;
    let k = kind(&e.tag)?;
    let current = inspect(src, id)?;
    match property {
        Property::Name => replace_attr(src, e.span, "data-name", value),
        Property::Fill => {
            if value.is_empty() || value.contains([';', '{', '}', '<', '>']) {
                return Err(EditError("Invalid fill"));
            }
            // A style or stylesheet can override a presentation attribute.
            if geometry_kind(src, &doc, e) != Geometry::Plain {
                return Err(EditError("Computed fill is unsupported"));
            }
            replace_attr(src, e.span, "fill", value)
        }
        Property::Text => {
            if k != ShapeKind::Text || current.text.is_none() {
                return Err(EditError("Only plain text is editable"));
            }
            let end = src[e.span.open_end..e.span.stop]
                .rfind("</")
                .ok_or(EditError("Invalid text"))?
                + e.span.open_end;
            let mut out = src.to_owned();
            out.replace_range(e.span.open_end..end, &escaped(value));
            Ok(out)
        }
        Property::X | Property::Y | Property::Width | Property::Height => {
            if !current.geometry_editable {
                return Err(EditError("Computed or transformed geometry is unsupported"));
            }
            let n = strict_number(Some(value), 0.0).ok_or(EditError("Invalid number"))?;
            if matches!(property, Property::Width | Property::Height) && n < 0.0 {
                return Err(EditError("Size must be nonnegative"));
            }
            match (k, property) {
                (ShapeKind::Text, Property::Width | Property::Height) => {
                    Err(EditError("Text size is unsupported"))
                }
                (ShapeKind::Ellipse, Property::X) => replace_attr(
                    src,
                    e.span,
                    "cx",
                    &(n + current.width.unwrap_or(0.0) / 2.0).to_string(),
                ),
                (ShapeKind::Ellipse, Property::Y) => replace_attr(
                    src,
                    e.span,
                    "cy",
                    &(n + current.height.unwrap_or(0.0) / 2.0).to_string(),
                ),
                (ShapeKind::Ellipse, Property::Width | Property::Height) => {
                    let (center, radius, origin) = if property == Property::Width {
                        ("cx", "rx", current.x)
                    } else {
                        ("cy", "ry", current.y)
                    };
                    let intermediate = replace_attr(
                        src,
                        e.span,
                        center,
                        &(origin.unwrap_or(0.0) + n / 2.0).to_string(),
                    )?;
                    let doc2 = document(&intermediate)?;
                    let (e2, _) = target(&intermediate, id, &doc2)?;
                    replace_attr(&intermediate, e2.span, radius, &(n / 2.0).to_string())
                }
                (_, p) => {
                    let key = match p {
                        Property::X => "x",
                        Property::Y => "y",
                        Property::Width => "width",
                        Property::Height => "height",
                        _ => unreachable!(),
                    };
                    replace_attr(src, e.span, key, &n.to_string())
                }
            }
        }
    }
}
pub fn move_layer(src: &str, id: &str, dx: f64, dy: f64) -> Result<String, EditError> {
    let v = inspect(src, id)?;
    if !v.geometry_editable || !dx.is_finite() || !dy.is_finite() {
        return Err(EditError("Unsupported move"));
    }
    let x = v.x.ok_or(EditError("Unsupported move"))? + dx;
    let y = v.y.ok_or(EditError("Unsupported move"))? + dy;
    let first = set_property(src, id, Property::X, &x.to_string())?;
    set_property(&first, id, Property::Y, &y.to_string())
}
pub fn delete_layer(src: &str, id: &str) -> Result<String, EditError> {
    let doc = document(src)?;
    let (e, _) = target(src, id, &doc)?;
    let mut out = src.to_owned();
    out.replace_range(e.span.start..e.span.stop, "");
    Ok(out)
}
pub fn add_shape(
    src: &str,
    shape: ShapeKind,
    x: f64,
    y: f64,
) -> Result<(String, String), EditError> {
    if strict_number(Some(&x.to_string()), 0.0).is_none()
        || strict_number(Some(&y.to_string()), 0.0).is_none()
    {
        return Err(EditError("Invalid position"));
    }
    let doc = document(src)?;
    let root = &doc.elements[0];
    if geometry_kind(src, &doc, root) != Geometry::Plain {
        return Err(EditError(
            "Computed or transformed frame geometry is unsupported",
        ));
    }
    let mark = match shape {
        ShapeKind::Rect => {
            format!("<rect x=\"{x}\" y=\"{y}\" width=\"120\" height=\"80\" fill=\"#6c8cff\"/>")
        }
        ShapeKind::Ellipse => format!(
            "<ellipse cx=\"{}\" cy=\"{}\" rx=\"60\" ry=\"40\" fill=\"#6c8cff\"/>",
            x + 60.0,
            y + 40.0
        ),
        ShapeKind::Text => format!("<text x=\"{x}\" y=\"{y}\" fill=\"#222222\">Text</text>"),
    };
    let mut out = src.to_owned();
    let pos;
    if root.span.stop == root.span.open_end {
        let tag = &src[root.span.start..root.span.open_end];
        let slash = tag.rfind('/').ok_or(EditError("Invalid SVG root"))? + root.span.start;
        out.replace_range(slash..root.span.open_end, &format!(">{mark}</svg>"));
        pos = slash + 1;
    } else {
        pos = src[..root.span.stop]
            .rfind("</")
            .ok_or(EditError("Invalid SVG root"))?;
        out.insert_str(pos, &mark);
    }
    if out.len() > MAX_FRAME_BYTES as usize {
        return Err(EditError("SVG exceeds size limit"));
    }
    let parsed = parse_frame(&out, FrameKind::Svg);
    let id = parsed
        .layers
        .iter()
        .find(|l| l.span.start == pos)
        .ok_or(EditError("Layer limit reached"))?
        .id
        .clone();
    Ok((out, id))
}
pub fn hit_test(src: &str, x: f64, y: f64) -> Option<String> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let doc = document(src).ok()?;
    let parsed = parse_frame(src, FrameKind::Svg);
    enum Hit {
        Found(String),
        Blocked,
        Miss,
    }
    fn hit(src: &str, doc: &Doc, layers: &[Layer], x: f64, y: f64) -> Hit {
        for layer in layers.iter().rev() {
            match hit(src, doc, &layer.children, x, y) {
                Hit::Miss => {}
                other => return other,
            }
            let Some(e) = doc.elements.iter().find(|e| e.span == layer.span) else {
                return Hit::Blocked;
            };
            // Containers paint only their children, provided the layer tree did not truncate them.
            if matches!(e.tag.as_str(), "g" | "svg") {
                if layer.children.is_empty()
                    && e.end
                        > doc
                            .elements
                            .iter()
                            .position(|el| el.span == e.span)
                            .unwrap_or(0)
                            + 1
                {
                    return Hit::Blocked;
                }
                continue;
            }
            let Ok(k) = kind(&e.tag) else {
                return Hit::Blocked;
            };
            let Ok(a) = attrs(src, e.span) else {
                return Hit::Blocked;
            };
            let geometry_kind = geometry_kind(src, doc, e);
            if geometry_kind == Geometry::Unknown
                || doc
                    .elements
                    .iter()
                    .filter(|p| p.span.start <= e.span.start && p.span.stop >= e.span.stop)
                    .any(|p| {
                        attrs(src, p.span)
                            .ok()
                            .and_then(|a| raw(src, &a, "stroke"))
                            .is_some_and(|v| v != "none")
                    })
            {
                return Hit::Blocked;
            }
            // A layer without fill or stroke still has editable geometry in the inspector.
            let fill = doc
                .elements
                .iter()
                .rev()
                .filter(|p| p.span.start <= e.span.start && p.span.stop >= e.span.stop)
                .find_map(|p| attrs(src, p.span).ok().and_then(|a| raw(src, &a, "fill")));
            if fill.is_some_and(|color| color.trim().eq_ignore_ascii_case("none")) {
                continue;
            }
            if k == ShapeKind::Text {
                // SVG text has no reliable horizontal bounds without shaping. A generous vertical
                // band avoids masking the entire frame while leaving all plausible glyphs blocked.
                if e.span.stop <= e.span.open_end
                    || [
                        "dx",
                        "dy",
                        "rotate",
                        "textLength",
                        "lengthAdjust",
                        "baseline-shift",
                        "writing-mode",
                    ]
                    .iter()
                    .any(|key| raw(src, &a, key).is_some())
                {
                    return Hit::Blocked;
                }
                let body = &src[e.span.open_end..e.span.stop];
                let Some(end) = body.rfind("</") else {
                    return Hit::Blocked;
                };
                if body[..end].contains(['<', '\n', '\r']) {
                    return Hit::Blocked;
                }
                let Some(baseline) = strict_number(raw(src, &a, "y"), 0.0) else {
                    return Hit::Blocked;
                };
                let mut font_size = 16.0;
                for ancestor in doc
                    .elements
                    .iter()
                    .filter(|p| p.span.start <= e.span.start && p.span.stop >= e.span.stop)
                {
                    let Ok(at) = attrs(src, ancestor.span) else {
                        return Hit::Blocked;
                    };
                    if [
                        "baseline-shift",
                        "dominant-baseline",
                        "alignment-baseline",
                        "writing-mode",
                        "text-orientation",
                    ]
                    .iter()
                    .any(|key| raw(src, &at, key).is_some())
                    {
                        return Hit::Blocked;
                    }
                    if let Some(raw_size) = raw(src, &at, "font-size") {
                        let Some(size) = strict_number(
                            Some(raw_size.trim().strip_suffix("px").unwrap_or(raw_size)),
                            0.0,
                        ) else {
                            return Hit::Blocked;
                        };
                        if size <= 0.0 {
                            return Hit::Blocked;
                        }
                        font_size = size;
                    }
                }
                if (y - baseline).abs() > font_size * 4.0 {
                    continue;
                }
                return Hit::Blocked;
            }
            let Some((lx, ly, Some(w), Some(h))) = geometry(src, &a, k) else {
                return Hit::Blocked;
            };
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let inside = match k {
                ShapeKind::Rect => {
                    let rx_raw = raw(src, &a, "rx");
                    let ry_raw = raw(src, &a, "ry");
                    let Some(rx) = strict_number(rx_raw.or(ry_raw), 0.0) else {
                        return Hit::Blocked;
                    };
                    let Some(ry) = strict_number(ry_raw.or(rx_raw), 0.0) else {
                        return Hit::Blocked;
                    };
                    if rx < 0.0 || ry < 0.0 {
                        return Hit::Blocked;
                    }
                    let rx = rx.min(w / 2.0);
                    let ry = ry.min(h / 2.0);
                    if x < lx || x > lx + w || y < ly || y > ly + h {
                        false
                    } else if rx == 0.0 || ry == 0.0 {
                        true
                    } else {
                        let cx = x.clamp(lx + rx, lx + w - rx);
                        let cy = y.clamp(ly + ry, ly + h - ry);
                        ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
                    }
                }
                ShapeKind::Ellipse => {
                    ((x - lx - w / 2.0) / (w / 2.0)).powi(2)
                        + ((y - ly - h / 2.0) / (h / 2.0)).powi(2)
                        <= 1.0
                }
                ShapeKind::Text => return Hit::Blocked,
            };
            if inside {
                return match geometry_kind {
                    Geometry::Plain => Hit::Found(layer.id.clone()),
                    _ => Hit::Blocked,
                };
            }
        }
        Hit::Miss
    }
    match hit(src, &doc, &parsed.layers, x, y) {
        Hit::Found(id) => Some(id),
        Hit::Blocked | Hit::Miss => None,
    }
}
