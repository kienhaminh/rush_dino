//! Bot cursors on an open file, Figma style: each bot working in the file's team chat has a
//! cursor that rests where it really works and a label saying what it does. The server names the
//! file, the tool and the place the bot took on (`GET /api/spaces/:id/cursors`); the page reads
//! the file again and finds what the change landed on, so the cursor points at it. Nothing is
//! guessed: a bot with neither a change nor a place it named waits at the page's edge.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::Deserialize;

/// How often an open file asks where the bots are.
pub const CURSOR_POLL: Duration = Duration::from_millis(700);
/// How long a cursor glides and a finished one fades: the theme's animation timing.
pub use crate::theme::{CURSOR_FADE as FADE, CURSOR_GLIDE as GLIDE};
/// A finished call keeps naming what the bot did for this long; after it, a bot still at work
/// is thinking.
pub const STEP_HOLD: Duration = Duration::from_secs(6);
/// A bot that stopped shows "Done" this long before its cursor fades.
pub const DONE_HOLD: Duration = Duration::from_secs(3);
/// A change and a bot's edit seen this close together are the same edit.
const SAME_EDIT: Duration = Duration::from_secs(12);
/// How long a change is kept to be matched with an edit.
const CHANGES_KEPT: Duration = Duration::from_secs(60);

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
    /// Its latest call on this file: where the cursor rests.
    #[serde(default)]
    pub at: Option<CursorStep>,
    /// The place in the file it named for its part of the work.
    #[serde(default)]
    pub area: Option<String>,
}

impl FileCursor {
    /// The newest call the server lists for this bot; 0 when it lists none.
    fn latest_seq(&self) -> u64 {
        let seq = |step: &Option<CursorStep>| step.as_ref().map_or(0, |step| step.seq);
        seq(&self.doing).max(seq(&self.at))
    }
}

// ---- What changed in the file -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeVerb {
    /// Only text between tags changed.
    Typing,
    /// Only position attributes (x, y, transform…) of one element changed.
    Moving,
    /// A new element was added.
    Adding,
    /// A new frame appeared on a canvas.
    Drawing,
    Editing,
}

/// A change the page saw in the file, on what it landed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub verb: ChangeVerb,
    /// What changed, as the label names it: "Melody in Chorus".
    pub what: Option<String>,
    /// The words a bot could have named this place with, to tell two bots' changes apart.
    pub about: String,
    /// Where it is on the page, best first: a place that is not on screen gives way to the next.
    pub spots: Vec<String>,
}

// ---- Places --------------------------------------------------------------------------------

/// A place's words without case or plural, so "drum" finds "Drums".
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|word| word.to_lowercase())
        .map(|word| word.strip_suffix('s').map(str::to_owned).unwrap_or(word))
        .filter(|word| !word.is_empty())
        .collect()
}

/// The place `area` speaks of: of the names whose every word is in it, the one that says most.
pub fn find_area<'a>(area: &str, names: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    let area = words(area);
    let mut best = None;
    for (ix, name) in names.into_iter().enumerate() {
        let name = words(name);
        if !name.is_empty()
            && name.iter().all(|word| area.contains(word))
            && best.is_none_or(|(_, most)| name.len() > most)
        {
            best = Some((ix, name.len()));
        }
    }
    best.map(|(ix, _)| ix)
}

// ---- Labels ----------------------------------------------------------------------------------

/// A step in words: "Editing Hero", "Typing in Title", "Talking to Pixel". `target` names the
/// step's path, `change` what the page saw change there, `to` the teammate a message goes to.
pub fn step_label(
    step: &CursorStep,
    target: Option<&str>,
    change: Option<&Change>,
    to: Option<&str>,
) -> String {
    let on = |verb: &str, what: Option<&str>, alone: &str| match what {
        Some(what) => format!("{verb} {what}"),
        None => alone.to_owned(),
    };
    match step.action {
        CursorAction::View => on("Looking at", target, "Looking around"),
        CursorAction::Edit | CursorAction::Create => match change {
            Some(change) => {
                let what = change.what.as_deref().or(target);
                match change.verb {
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

/// A cursor's tip on the page, in px, and the box it outlines (left, top, width, height).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub outline: Option<(f32, f32, f32, f32)>,
}

/// How far apart cursors waiting along the top sit, so a short tag never runs into the next.
const PARKED_STEP: f32 = 220.0;

/// Where a bot that works nowhere on the shown page waits: in a row from `left` at `y`.
pub fn parked_spot((left, y): (f32, f32), slot: usize) -> Spot {
    Spot {
        x: left + slot as f32 * PARKED_STEP,
        y,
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

// ---- The page's cursors ----------------------------------------------------------------------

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
    /// What the glide was aimed at, and where that was drawn.
    pub aimed_on: Option<(String, (f32, f32))>,
    /// The latest call and when the window saw it, and saw it finished.
    doing_seen: Option<(u64, Instant, Option<Instant>)>,
    /// The resting call and when the window saw it.
    at_seen: Option<(u64, Instant)>,
    inactive_since: Option<Instant>,
    /// The last change it made here.
    last: Option<Change>,
}

impl ShownCursor {
    fn new() -> Self {
        Self {
            glide: None,
            aimed_on: None,
            doing_seen: None,
            at_seen: None,
            inactive_since: None,
            last: None,
        }
    }

    fn gone(&self, now: Instant) -> bool {
        self.inactive_since
            .is_some_and(|since| now.saturating_duration_since(since) >= DONE_HOLD + FADE)
    }
}

/// The cursors a page shows, with the changes it saw in the file.
#[derive(Debug, Clone, Default)]
pub struct CursorBoard {
    pub cursors: Vec<FileCursor>,
    pub shown: HashMap<String, ShownCursor>,
    /// The changes the page saw at each path, together with those read at the same time.
    changes: Vec<(String, Vec<Change>, Instant)>,
    /// The newest finished edit the file was reread for.
    reread_seq: u64,
    /// The newest call seen of each bot since the server started.
    bot_seqs: HashMap<String, u64>,
    /// A cursor read is on its way.
    pub loading: bool,
}

impl CursorBoard {
    /// Takes the server's list. Bots it no longer lists keep their cursor until it fades.
    /// Returns whether a bot finished an edit the file has not been reread for.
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
        if self.server_restarted(&list) {
            self.reread_seq = 0;
            self.bot_seqs.clear();
            self.cursors.clear();
        }
        for cursor in list.iter().filter(|cursor| cursor.latest_seq() > 0) {
            let seen = self.bot_seqs.entry(cursor.bot_id.clone()).or_default();
            *seen = (*seen).max(cursor.latest_seq());
        }
        let mut merged = list;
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
        merged.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
        self.shown
            .retain(|bot, _| merged.iter().any(|c| &c.bot_id == bot));
        self.cursors = merged;
        self.remember();
        let newest = self
            .cursors
            .iter()
            .filter_map(|c| c.at.as_ref())
            .filter(|s| s.changes_files() && !s.running)
            .map(|s| s.seq)
            .max()
            .unwrap_or(0);
        let reread = newest > self.reread_seq;
        self.reread_seq = self.reread_seq.max(newest);
        reread
    }

    /// The server counts calls from 1 again after it starts: a bot's newest call is older than
    /// one already seen, or only bots not seen before are listed, below the last reread.
    fn server_restarted(&self, list: &[FileCursor]) -> bool {
        let newest = list.iter().map(FileCursor::latest_seq).max().unwrap_or(0);
        let went_back = list.iter().any(|cursor| {
            let seq = cursor.latest_seq();
            seq > 0
                && self
                    .bot_seqs
                    .get(&cursor.bot_id)
                    .is_some_and(|seen| seq < *seen)
        });
        let all_new = !list.iter().any(|c| self.bot_seqs.contains_key(&c.bot_id));
        went_back || (all_new && newest > 0 && newest < self.reread_seq)
    }

    /// The page saw `path` change, in one or more places.
    pub fn note_changes(&mut self, path: &str, changes: Vec<Change>, now: Instant) {
        if changes.is_empty() {
            return;
        }
        self.changes
            .retain(|(_, _, seen)| now.saturating_duration_since(*seen) < CHANGES_KEPT);
        self.changes.push((path.to_owned(), changes, now));
        self.remember();
    }

    #[cfg(all(test, feature = "visual-snapshot"))]
    pub fn changes_in(&self, path: &str) -> Vec<(ChangeVerb, Option<String>, Vec<String>)> {
        self.changes
            .iter()
            .filter(|(at, ..)| at == path)
            .flat_map(|(_, changes, _)| changes)
            .map(|change| (change.verb, change.what.clone(), change.spots.clone()))
            .collect()
    }

    /// Keeps each bot's change for when it goes on to something else.
    fn remember(&mut self) {
        for cursor in &self.cursors {
            let last = self.change_for(cursor).cloned();
            if let Some(shown) = self.shown.get_mut(&cursor.bot_id)
                && last.is_some()
            {
                shown.last = last;
            }
        }
    }

    /// The change a bot's resting call made: the one read nearest to when the page saw the call.
    /// Of several read together, the one in the place the bot took on.
    pub fn change_for(&self, cursor: &FileCursor) -> Option<&Change> {
        let step = cursor.at.as_ref().filter(|s| s.changes_files())?;
        let path = step.path.as_deref()?;
        let (_, seen) = self.shown.get(&cursor.bot_id)?.at_seen?;
        let apart = |at: Instant| {
            at.saturating_duration_since(seen)
                .max(seen.saturating_duration_since(at))
        };
        let (_, changes, _) = self
            .changes
            .iter()
            .filter(|(at, _, when)| at == path && apart(*when) <= SAME_EDIT)
            .min_by_key(|(_, _, when)| apart(*when))?;
        let area = words(cursor.area.as_deref().unwrap_or_default());
        let named = |change: &Change| {
            words(&change.about)
                .iter()
                .filter(|word| area.contains(word))
                .count()
        };
        // The first of the best: `max_by_key` alone would take the last.
        changes.iter().rev().max_by_key(|change| named(change))
    }

    /// Where the bot's last change landed, while it reads or thinks before the next one.
    pub fn last_change(&self, cursor: &FileCursor) -> Option<&Change> {
        self.change_for(cursor)
            .or(self.shown.get(&cursor.bot_id)?.last.as_ref())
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

    /// A cursor is mid-glide or mid-fade, so the page repaints every frame.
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

#[cfg(test)]
mod tests;
