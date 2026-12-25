//! Where a bot's cursor rests on a canvas: a frame, and the layer its last edit changed.

use std::collections::HashMap;

use super::{CanvasPage, FrameSize, Layer, LayerKind, LayerProps, ParsedFrame, parse_attrs};
use crate::models::cursors::{Change, ChangeVerb, Spot};
use crate::models::spaces::file_stem;

/// Attributes that only move an element.
const MOVE_ATTRS: [&str; 11] = [
    "x",
    "y",
    "cx",
    "cy",
    "x1",
    "y1",
    "x2",
    "y2",
    "dx",
    "dy",
    "transform",
];

// ---- What changed in a frame -----------------------------------------------------------------

/// How `new` differs from `old`, located on `parsed` (the layers of `new`): the innermost
/// layer holding every changed byte, or the first element added.
pub fn describe_change(old: &str, new: &str, parsed: &ParsedFrame) -> Option<Change> {
    let on = |verb, layer: Option<&Layer>| Change {
        verb,
        what: layer.map(layer_label),
        about: String::new(),
        spots: layer.map(|layer| layer.id.clone()).into_iter().collect(),
    };
    if old == new {
        return None;
    }
    let (ob, nb) = (old.as_bytes(), new.as_bytes());
    let mut start = ob.iter().zip(nb).take_while(|(a, b)| a == b).count();
    while !new.is_char_boundary(start) {
        start -= 1;
    }
    let room = ob.len().min(nb.len()) - start;
    let mut same_tail = ob
        .iter()
        .rev()
        .zip(nb.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !new.is_char_boundary(nb.len() - same_tail) || !old.is_char_boundary(ob.len() - same_tail)
    {
        same_tail -= 1;
    }
    let (new_end, old_end) = (nb.len() - same_tail, ob.len() - same_tail);
    let (added, removed) = (&new[start..new_end], &old[start..old_end]);
    if removed.trim().is_empty() && added.contains('<') {
        // An inserted element can share its first bytes with the next one: start at its `<`.
        let from = new[..start]
            .rfind('<')
            .filter(|lt| !new[*lt..start].contains('>'))
            .unwrap_or(start);
        if let Some(layer) = first_starting_in(&parsed.layers, from, new_end) {
            return Some(on(ChangeVerb::Adding, Some(layer)));
        }
    }
    let Some(layer) = innermost_holding(&parsed.layers, start, new_end) else {
        return Some(on(ChangeVerb::Editing, None));
    };
    let tags = |s: &str| s.contains(['<', '>']);
    let verb = if start >= layer.span.open_end && !tags(added) && !tags(removed) {
        ChangeVerb::Typing
    } else if new_end <= layer.span.open_end
        && only_moved(old, new, layer, old_end as isize - new_end as isize)
    {
        ChangeVerb::Moving
    } else {
        ChangeVerb::Editing
    };
    Some(on(verb, Some(layer)))
}

/// The innermost layer whose element holds `start..end`.
fn innermost_holding(layers: &[Layer], start: usize, end: usize) -> Option<&Layer> {
    let layer = layers
        .iter()
        .find(|l| l.span.start <= start && end <= l.span.stop && l.span.start < l.span.stop)?;
    Some(innermost_holding(&layer.children, start, end).unwrap_or(layer))
}

/// The first layer, in document order, whose element starts in `start..end`.
fn first_starting_in(layers: &[Layer], start: usize, end: usize) -> Option<&Layer> {
    for layer in layers {
        if (start..end).contains(&layer.span.start) {
            return Some(layer);
        }
        if layer.span.start < start
            && start < layer.span.stop
            && let Some(found) = first_starting_in(&layer.children, start, end)
        {
            return Some(found);
        }
    }
    None
}

/// The change sits in `layer`'s start tag and touches only position attributes. `shift` is how
/// many bytes longer the old markup is than the new.
fn only_moved(old: &str, new: &str, layer: &Layer, shift: isize) -> bool {
    let attrs = |src: &str, end: usize| -> Option<HashMap<String, String>> {
        let tag = src.get(layer.span.start..end)?;
        let inner = tag.get(1 + layer.tag.len()..tag.len().checked_sub(1)?)?;
        Some(parse_attrs(inner).into_iter().collect())
    };
    let old_end = layer.span.open_end as isize + shift;
    let (Some(before), Some(after)) = (
        attrs(old, old_end.max(0) as usize),
        attrs(new, layer.span.open_end),
    ) else {
        return false;
    };
    let mut changed = before
        .keys()
        .chain(after.keys())
        .filter(|k| before.get(*k) != after.get(*k))
        .peekable();
    changed.peek().is_some() && changed.all(|k| MOVE_ATTRS.contains(&k.as_str()))
}

// ---- Labels ----------------------------------------------------------------------------------

/// What a path inside the canvas is called on its cursor: the canvas, a page or a frame.
pub fn target_name(path: &str, canvas: &str, pages: &[CanvasPage]) -> String {
    if path == canvas || path.strip_prefix(canvas) == Some("/canvas.json") {
        return "the canvas".to_owned();
    }
    for page in pages {
        if let Some(frame) = page.frames.iter().find(|f| f.path == path) {
            return frame.name.clone();
        }
        if !page.folder.is_empty() && path == format!("{canvas}/{}", page.folder) {
            return format!("the {} page", page.name);
        }
    }
    file_stem(path).to_owned()
}

// ---- Where a cursor points -------------------------------------------------------------------

/// How far apart cursors resting on one frame sit: each next one clears the tag under the one
/// before (the tag hangs 14 to 34 px below the tip).
const SLOT_STEP: (f32, f32) = (24.0, 40.0);
/// The spot on a frame drawn at `origin` (its top-left, px) and `zoom`: the center of the
/// layer's declared box, the layer's declared point, or a place inside the frame set by `slot`
/// so cursors on one frame do not cover each other. `outline` draws the box being changed.
pub fn frame_spot(
    origin: (f32, f32),
    size: FrameSize,
    layer: Option<&LayerProps>,
    zoom: f32,
    slot: usize,
    outline: bool,
) -> Spot {
    let (w, h) = (size.width as f32 * zoom, size.height as f32 * zoom);
    let at = |x: f64, y: f64| (origin.0 + x as f32 * zoom, origin.1 + y as f32 * zoom);
    if let Some(props) = layer {
        if let (Some(x), Some(y), Some(bw), Some(bh)) =
            (props.x, props.y, props.width, props.height)
        {
            let (left, top) = at(x, y);
            let (bw, bh) = (bw as f32 * zoom, bh as f32 * zoom);
            let box_ = outline.then_some((left, top, bw, bh));
            return Spot {
                x: left + bw * 0.5,
                y: top + bh * 0.5,
                outline: box_,
            };
        }
        if let (Some(x), Some(y)) = (props.x, props.y) {
            let (x, y) = at(x, y);
            return Spot {
                x,
                y,
                outline: None,
            };
        }
    }
    let inside = |v: f32, side: f32| {
        if side > 16.0 {
            v.clamp(8.0, side - 8.0)
        } else {
            side * 0.5
        }
    };
    let step = slot as f32;
    Spot {
        x: origin.0 + inside(w * 0.5 + step * SLOT_STEP.0, w),
        y: origin.1 + inside(h * 0.4 + step * SLOT_STEP.1, h),
        outline: outline.then_some((origin.0, origin.1, w, h)),
    }
}

/// The layer a change landed on, as the cursor names it: text by its words, others by name.
pub fn layer_label(layer: &Layer) -> String {
    match layer.kind {
        LayerKind::Text if !layer.named && !layer.name.is_empty() && layer.name != layer.tag => {
            format!("“{}”", layer.name)
        }
        _ => layer.name.clone(),
    }
}

#[cfg(test)]
mod tests;
