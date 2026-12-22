//! Bot cursors on a canvas, Figma style: each bot working in the canvas's team chat has a cursor
//! that rests where its tool calls really work (a frame, the layer its last edit changed, or the
//! canvas as a whole) and a label saying what it does. The server names the frame and the tool
//! (`GET /api/spaces/:id/cursors`); the window reads the frame again and finds the layer the
//! change landed on, so the cursor points at it. Nothing is guessed: a bot that has touched no
//! frame yet waits at the top of the board.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::{CanvasPage, FrameSize, Layer, LayerKind, LayerProps, ParsedFrame, parse_attrs};

/// How often an open canvas asks where the bots are.
pub const CURSOR_POLL: Duration = Duration::from_millis(700);
/// How long a cursor glides and a finished one fades: the theme's animation timing.
pub use crate::theme::{CURSOR_FADE as FADE, CURSOR_GLIDE as GLIDE};
/// A finished call keeps naming what the bot did for this long; after it, a bot still at work
/// is thinking.
pub const STEP_HOLD: Duration = Duration::from_secs(6);
/// A bot that stopped shows "Done" this long before its cursor fades.
pub const DONE_HOLD: Duration = Duration::from_secs(3);
/// A frame change and a bot's edit seen this close together are the same edit.
const SAME_EDIT: Duration = Duration::from_secs(12);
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

// ---- Server answer ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorAction {
    View,
    Edit,
    Create,
    Search,
    Run,
    Message,
    Plan,
    Research,
    Reply,
    Ask,
    #[default]
    #[serde(other)]
    Other,
}

/// One tool call a bot made in the file's chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorStep {
    pub seq: u64,
    #[serde(default)]
    pub action: CursorAction,
    #[serde(default)]
    pub tool: String,
    /// Relative to the Space folder.
    #[serde(default)]
    pub path: Option<String>,
    /// The teammate a message goes to.
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub failed: bool,
}

impl CursorStep {
    fn changes_files(&self) -> bool {
        !self.failed && matches!(self.action, CursorAction::Edit | CursorAction::Create)
    }
}

/// One bot's cursor as the server lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCursor {
    pub bot_id: String,
    /// Still working in the file's chat.
    #[serde(default)]
    pub active: bool,
    /// Its latest call, whatever it works on.
    #[serde(default)]
    pub doing: Option<CursorStep>,
    /// Its latest call on this canvas: where the cursor rests.
    #[serde(default)]
    pub at: Option<CursorStep>,
}

// ---- What changed in a frame -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeVerb {
    /// Only text between tags changed.
    Typing,
    /// Only position attributes (x, y, transform…) of one element changed.
    Moving,
    /// A new element was added.
    Adding,
    /// A new frame appeared.
    Drawing,
    Editing,
}

/// A change the window saw in a frame, on the layer it landed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameChange {
    pub layer: Option<String>,
    pub verb: ChangeVerb,
}

/// How `new` differs from `old`, located on `parsed` (the layers of `new`): the innermost
/// layer holding every changed byte, or the first element added.
pub fn describe_change(old: &str, new: &str, parsed: &ParsedFrame) -> Option<FrameChange> {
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
            return Some(FrameChange {
                layer: Some(layer.id.clone()),
                verb: ChangeVerb::Adding,
            });
        }
    }
    let Some(layer) = innermost_holding(&parsed.layers, start, new_end) else {
        return Some(FrameChange {
            layer: None,
            verb: ChangeVerb::Editing,
        });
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
    Some(FrameChange {
        layer: Some(layer.id.clone()),
        verb,
    })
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
    if path == canvas {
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
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem })
        .to_owned()
}

/// A step in words: "Editing Hero", "Typing in Title", "Talking to Pixel". `target` names the
/// step's path, `change` what the window saw change there (with its layer's name), `to` the
/// teammate a message goes to.
pub fn step_label(
    step: &CursorStep,
    target: Option<&str>,
    change: Option<(ChangeVerb, Option<&str>)>,
    to: Option<&str>,
) -> String {
    let on = |verb: &str, what: Option<&str>, alone: &str| match what {
        Some(what) => format!("{verb} {what}"),
        None => alone.to_owned(),
    };
    match step.action {
        CursorAction::View => on("Looking at", target, "Looking around"),
        CursorAction::Edit | CursorAction::Create => match change {
            Some((verb, layer)) => {
                let what = layer.or(target);
                match verb {
                    ChangeVerb::Typing => on("Typing in", what, "Typing"),
                    ChangeVerb::Moving => on("Moving", what, "Moving"),
                    ChangeVerb::Adding => on("Adding", what, "Adding"),
                    ChangeVerb::Drawing => on("Drawing", target, "Drawing"),
                    ChangeVerb::Editing => on("Editing", what, "Editing"),
                }
            }
            None if step.action == CursorAction::Create => on("Adding", target, "Adding a file"),
            None => on("Editing", target, "Editing"),
        },
        CursorAction::Search => "Searching files".to_owned(),
        CursorAction::Run => on("Rendering", target, "Rendering video"),
        CursorAction::Message => on("Talking to", to, "Talking to the team"),
        CursorAction::Plan => "Planning".to_owned(),
        CursorAction::Research => "Researching".to_owned(),
        CursorAction::Reply => "Writing to you".to_owned(),
        CursorAction::Ask => "Asking you".to_owned(),
        CursorAction::Other => "Working".to_owned(),
    }
}

// ---- Where a cursor points -------------------------------------------------------------------

/// A cursor's tip on the board, in px, and the box it outlines (left, top, width, height).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub outline: Option<(f32, f32, f32, f32)>,
}

/// How far apart cursors resting on one frame sit: each next one clears the tag under the one
/// before (the tag hangs 14 to 34 px below the tip).
const SLOT_STEP: (f32, f32) = (24.0, 40.0);
/// How far apart cursors waiting along the top sit, so a short tag never runs into the next.
const PARKED_STEP: f32 = 220.0;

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

/// Where a bot that touched no frame on the shown page waits: along the top of the board.
pub fn parked_spot(left: f32, slot: usize) -> Spot {
    Spot {
        x: left + slot as f32 * PARKED_STEP,
        y: 22.0,
        outline: None,
    }
}

// ---- Motion ----------------------------------------------------------------------------------

/// A cursor moving between two spots, eased out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    from: (f32, f32),
    to: (f32, f32),
    started: Instant,
}

impl Glide {
    pub fn at(point: (f32, f32), now: Instant) -> Self {
        Self {
            from: point,
            to: point,
            started: now,
        }
    }

    pub fn position(&self, now: Instant) -> (f32, f32) {
        let t = (now.saturating_duration_since(self.started).as_secs_f32() / GLIDE.as_secs_f32())
            .clamp(0.0, 1.0);
        let eased = crate::theme::ease_out_cubic(t);
        (
            self.from.0 + (self.to.0 - self.from.0) * eased,
            self.from.1 + (self.to.1 - self.from.1) * eased,
        )
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.started) < GLIDE
    }

    /// Heads to `to` from where the cursor is now; `snap` jumps there instead.
    pub fn aim(&mut self, to: (f32, f32), now: Instant, snap: bool) {
        if snap {
            *self = Self::at(to, now);
        } else if (to.0 - self.to.0).abs() > 0.5 || (to.1 - self.to.1).abs() > 0.5 {
            *self = Self {
                from: self.position(now),
                to,
                started: now,
            };
        }
    }
}

// ---- The board's cursors ---------------------------------------------------------------------

/// What a cursor's label says now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorStatus<'a> {
    /// Its turn ended.
    Done,
    /// At work, between calls.
    Thinking,
    Step(&'a CursorStep),
}

/// A shown cursor's own clock.
#[derive(Debug, Clone)]
pub struct ShownCursor {
    pub glide: Option<Glide>,
    /// The zoom and page the glide was aimed at; a change snaps it.
    pub aimed_on: Option<(String, u32)>,
    /// The latest call and when the window saw it, and saw it finished.
    doing_seen: Option<(u64, Instant, Option<Instant>)>,
    /// The resting call and when the window saw it.
    at_seen: Option<(u64, Instant)>,
    inactive_since: Option<Instant>,
}

impl ShownCursor {
    fn new() -> Self {
        Self {
            glide: None,
            aimed_on: None,
            doing_seen: None,
            at_seen: None,
            inactive_since: None,
        }
    }

    fn gone(&self, now: Instant) -> bool {
        self.inactive_since
            .is_some_and(|since| now.saturating_duration_since(since) >= DONE_HOLD + FADE)
    }
}

/// The cursors a canvas window shows, with the frame changes it saw.
#[derive(Debug, Clone, Default)]
pub struct CursorBoard {
    pub cursors: Vec<FileCursor>,
    pub shown: HashMap<String, ShownCursor>,
    /// The latest change the window saw in each frame, and when.
    changes: HashMap<String, (FrameChange, Instant)>,
    /// The newest finished edit the canvas was reread for.
    reread_seq: u64,
    /// The highest call sequence seen per bot in the current server lifetime.
    bot_seqs: HashMap<String, u64>,
    /// A cursor read is on its way.
    pub loading: bool,
}

impl CursorBoard {
    /// Takes the server's list. Bots it no longer lists keep their cursor until it fades.
    /// Returns whether a bot finished an edit the canvas has not been reread for.
    pub fn apply(&mut self, list: Vec<FileCursor>, now: Instant) -> bool {
        for cursor in &list {
            let shown = self
                .shown
                .entry(cursor.bot_id.clone())
                .or_insert_with(ShownCursor::new);
            if cursor.active {
                shown.inactive_since = None;
            } else {
                shown.inactive_since.get_or_insert(now);
            }
            shown.doing_seen = cursor.doing.as_ref().map(|step| match shown.doing_seen {
                Some((seq, seen, finished)) if seq == step.seq => {
                    (seq, seen, finished.or((!step.running).then_some(now)))
                }
                _ => (step.seq, now, (!step.running).then_some(now)),
            });
            shown.at_seen = cursor.at.as_ref().map(|step| match shown.at_seen {
                Some((seq, seen)) if seq == step.seq => (seq, seen),
                _ => (step.seq, now),
            });
        }
        let max_seen_seq = list
            .iter()
            .flat_map(|c| [c.doing.as_ref(), c.at.as_ref()])
            .flatten()
            .map(|s| s.seq)
            .max()
            .unwrap_or(0);
        let any_bot_regressed = list.iter().any(|c| {
            let max_bot = [c.doing.as_ref(), c.at.as_ref()]
                .into_iter()
                .flatten()
                .map(|s| s.seq)
                .max()
                .unwrap_or(0);
            max_bot > 0
                && self
                    .bot_seqs
                    .get(&c.bot_id)
                    .is_some_and(|prev| max_bot < *prev)
        });
        let any_existing_kept = list.iter().any(|c| self.bot_seqs.contains_key(&c.bot_id));
        let restarted = any_bot_regressed
            || (max_seen_seq > 0 && max_seen_seq < self.reread_seq && !any_existing_kept);
        if restarted {
            self.reread_seq = 0;
            self.bot_seqs.clear();
            self.cursors.clear();
            self.shown
                .retain(|bot, _| list.iter().any(|c| &c.bot_id == bot));
        }
        for c in &list {
            let max_bot = [c.doing.as_ref(), c.at.as_ref()]
                .into_iter()
                .flatten()
                .map(|s| s.seq)
                .max()
                .unwrap_or(0);
            if max_bot > 0 {
                let entry = self.bot_seqs.entry(c.bot_id.clone()).or_insert(0);
                *entry = (*entry).max(max_bot);
            }
        }
        let newest = list
            .iter()
            .filter_map(|c| c.at.as_ref())
            .filter(|s| s.changes_files() && !s.running)
            .map(|s| s.seq)
            .max()
            .unwrap_or(0);
        let mut merged = list;
        if !restarted {
            for old in std::mem::take(&mut self.cursors) {
                if merged.iter().any(|c| c.bot_id == old.bot_id) {
                    continue;
                }
                if let Some(shown) = self.shown.get_mut(&old.bot_id) {
                    shown.inactive_since.get_or_insert(now);
                    if !shown.gone(now) {
                        merged.push(FileCursor {
                            active: false,
                            ..old
                        });
                    }
                }
            }
        }
        merged.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
        self.shown
            .retain(|bot, _| merged.iter().any(|c| &c.bot_id == bot));
        self.cursors = merged;
        let reread = newest > self.reread_seq;
        self.reread_seq = self.reread_seq.max(newest);
        reread
    }

    /// The window saw `path` change.
    pub fn note_change(&mut self, path: &str, change: FrameChange, now: Instant) {
        self.changes.insert(path.to_owned(), (change, now));
    }

    /// The change a bot's resting call made: one the window saw on that frame around the time
    /// it saw the call.
    pub fn change_for(&self, cursor: &FileCursor) -> Option<&FrameChange> {
        let step = cursor.at.as_ref().filter(|s| s.changes_files())?;
        let (change, at) = self.changes.get(step.path.as_deref()?)?;
        let (_, seen) = self.shown.get(&cursor.bot_id)?.at_seen?;
        let apart = if *at > seen { *at - seen } else { seen - *at };
        (apart <= SAME_EDIT).then_some(change)
    }

    pub fn status<'a>(&self, cursor: &'a FileCursor, now: Instant) -> CursorStatus<'a> {
        if !cursor.active {
            return CursorStatus::Done;
        }
        let Some(step) = cursor.doing.as_ref() else {
            return CursorStatus::Thinking;
        };
        if step.running {
            return CursorStatus::Step(step);
        }
        let finished = self
            .shown
            .get(&cursor.bot_id)
            .and_then(|s| s.doing_seen)
            .and_then(|(_, _, done)| done);
        match finished {
            Some(done) if now.saturating_duration_since(done) < STEP_HOLD => {
                CursorStatus::Step(step)
            }
            _ => CursorStatus::Thinking,
        }
    }

    /// 1 while the bot works and for [`DONE_HOLD`] after, then fading to 0 over [`FADE`].
    pub fn opacity(&self, bot_id: &str, now: Instant, reduced: bool) -> f32 {
        let Some(since) = self.shown.get(bot_id).and_then(|s| s.inactive_since) else {
            return 1.0;
        };
        let after = now.saturating_duration_since(since);
        if after < DONE_HOLD {
            1.0
        } else if reduced {
            0.0
        } else {
            1.0 - ((after - DONE_HOLD).as_secs_f32() / FADE.as_secs_f32()).min(1.0)
        }
    }

    /// A cursor is mid-glide or mid-fade, so the board repaints every frame.
    pub fn animating(&self, now: Instant) -> bool {
        self.shown.values().any(|s| {
            s.glide.is_some_and(|g| g.moving(now))
                || s.inactive_since.is_some_and(|since| {
                    let after = now.saturating_duration_since(since);
                    after >= DONE_HOLD && after < DONE_HOLD + FADE
                })
        })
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
