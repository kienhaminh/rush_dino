//! Whole frames of a canvas: where they lie, making, copying and taking them away, and the steps
//! back over all of it and over the edits inside frames.
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use gpui::Context;

use super::editor::Snapshot;
use super::{FilePage, spawn_api};
use crate::models::canvas::board::{self, Arrange, Put};
use crate::models::canvas::deck::Slide;
use crate::models::canvas::index::{self, Place};
use crate::models::canvas::{
    FRAME_GAP, FrameContent, FrameKind, PlacedFrame, frame_key, markup, parts, shared,
};
use crate::models::spaces::{file_name, parent_path};

const MAX_STEPS: usize = 100;
const MAX_STEP_BYTES: usize = 16 * 1024 * 1024;
/// Moves of the same frames within this time are one step back, as when an arrow key is held.
const ONE_MOVE: Duration = Duration::from_millis(900);

const NEW_PAGE: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<style>\nbody { margin: 0; background: #fff; font: 16px/1.5 system-ui, sans-serif }\n</style>\n\
</head>\n<body>\n</body>\n</html>\n";
const NEW_DRAWING: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"960\" height=\"640\" \
viewBox=\"0 0 960 640\">\n</svg>\n";

/// Moves on their way to the canvas's index.
#[derive(Default)]
pub(super) struct Places {
    pub(super) waiting: BTreeMap<String, Option<Place>>,
    pub(super) saving: bool,
}

/// How to go back over one change.
pub(super) enum Step {
    /// The text a frame held.
    Text {
        path: String,
        source: String,
        layer: Option<String>,
    },
    /// The text a file held that frames share. `part` is what changed in it.
    Shared {
        path: String,
        part: String,
        source: String,
    },
    /// Where frames were, by their names in the index.
    Places(BTreeMap<String, Option<Place>>),
    /// The list of a deck's slides goes from the one to the other.
    Slides { from: Vec<Slide>, to: Vec<Slide> },
    /// A frame was made: take it away.
    Made { path: String },
    /// A frame was taken away: make it again.
    Gone { path: String, source: String },
}

impl Step {
    fn is_about(&self, frame: &str) -> bool {
        match self {
            Self::Text { path, .. }
            | Self::Shared { path, .. }
            | Self::Made { path }
            | Self::Gone { path, .. } => path == frame,
            Self::Places(_) | Self::Slides { .. } => false,
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Text { source, .. } | Self::Shared { source, .. } | Self::Gone { source, .. } => {
                source.len()
            }
            _ => 0,
        }
    }
}

#[derive(Default)]
pub(super) struct History {
    before: VecDeque<Vec<Step>>,
    after: Vec<Vec<Step>>,
    /// When the last step was recorded, while the next can still belong to it.
    last: Option<Instant>,
}

/// Whether a change goes on with the one before: the same frames moved further, or the same
/// element changed further. That is how a held arrow key or a dragged color arrives.
fn goes_on(before: &[Step], now: &[Step]) -> bool {
    match (before, now) {
        ([Step::Places(before)], [Step::Places(now)]) => before.keys().eq(now.keys()),
        (
            [
                Step::Text {
                    path: before,
                    layer: was @ Some(_),
                    ..
                },
            ],
            [Step::Text { path, layer, .. }],
        ) => before == path && was == layer,
        (
            [
                Step::Shared {
                    path: before,
                    part: was,
                    ..
                },
                ..,
            ],
            [Step::Shared { path, part, .. }],
        ) => before == path && was == part,
        _ => false,
    }
}

impl History {
    pub(super) fn record(&mut self, steps: Vec<Step>) {
        self.after.clear();
        let now = Instant::now();
        let recent = self
            .last
            .replace(now)
            .is_some_and(|at| now.duration_since(at) < ONE_MOVE);
        if recent && self.before.back().is_some_and(|last| goes_on(last, &steps)) {
            return;
        }
        self.before.push_back(steps);
        while self.before.len() > MAX_STEPS
            || self.before.iter().flatten().map(Step::bytes).sum::<usize>() > MAX_STEP_BYTES
        {
            self.before.pop_front();
        }
    }

    /// What comes next is a step of its own, however soon it comes.
    pub(super) fn part(&mut self) {
        self.last = None;
    }

    /// Something else wrote the frame, so going back over it would undo that too.
    pub(super) fn forget(&mut self, path: &str) {
        let keep = |steps: &Vec<Step>| !steps.iter().any(|step| step.is_about(path));
        self.before.retain(keep);
        self.after.retain(keep);
    }

    pub(super) fn can_step(&self, redo: bool) -> bool {
        if redo {
            !self.after.is_empty()
        } else {
            !self.before.is_empty()
        }
    }

    fn take(&mut self, redo: bool) -> Option<Vec<Step>> {
        self.last = None;
        if redo {
            self.after.pop()
        } else {
            self.before.pop_back()
        }
    }

    fn put(&mut self, redo: bool, steps: Vec<Step>) {
        if redo {
            self.before.push_back(steps);
        } else {
            self.after.push(steps);
        }
    }
}

/// `App.canvas/Home/Login.html`, or the first `Login 2.html` that is free.
pub(super) fn free_name(path: &str, taken: &HashSet<String>) -> String {
    let (folder, file) = (parent_path(path), file_name(path));
    let (stem, kind) = file.rsplit_once('.').unwrap_or((file, ""));
    // A copy of "Login 2" is "Login 3", not "Login 2 2".
    let base = stem
        .rsplit_once(' ')
        .filter(|(base, number)| {
            !base.is_empty() && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
        })
        .map_or(stem, |(base, _)| base);
    std::iter::once(path.to_owned())
        .chain((2..).map(|n| format!("{folder}/{base} {n}.{kind}")))
        .find(|path| !taken.contains(&path.to_lowercase()))
        .expect("the names never run out")
}

impl FilePage {
    fn index_key<'a>(&self, path: &'a str) -> &'a str {
        index::key(&self.path, path)
    }

    fn kept_place(&self, path: &str) -> Option<Place> {
        let detail = self.canvas.detail.as_ref()?;
        detail.index.places.get(self.index_key(path)).copied()
    }

    /// The names in use on the canvas, as a case-blind disk sees them.
    pub(super) fn frame_names(&self) -> HashSet<String> {
        let pages = self.canvas.detail.iter().flat_map(|detail| &detail.pages);
        pages
            .flat_map(|page| &page.frames)
            .map(|frame| frame.path.to_lowercase())
            .collect()
    }

    // ---- Places ----

    /// Puts frames where the user did, and keeps the others where they are now.
    pub(super) fn put_frames(&mut self, puts: &[Put], cx: &mut Context<Self>) {
        let shown = self.canvas.placed();
        let changes = board::places(&shown, |path| self.kept_place(path), puts)
            .into_iter()
            .map(|(path, place)| (self.index_key(&path).to_owned(), Some(place)))
            .collect();
        let before = self.set_places(changes, cx);
        self.record_places(before);
    }

    pub(super) fn arrange_frames(&mut self, how: Arrange, cx: &mut Context<Self>) {
        let picked = self.canvas.picked_frames();
        let puts: Vec<_> = board::arrange(&picked.iter().collect::<Vec<_>>(), how)
            .into_iter()
            .map(|(path, x, y)| Put {
                path,
                x,
                y,
                w: 0.0,
                h: 0.0,
                sized: false,
            })
            .collect();
        self.put_frames(&puts, cx);
    }

    fn record_places(&mut self, before: BTreeMap<String, Option<Place>>) {
        if !before.is_empty() {
            self.canvas_editor
                .history
                .record(vec![Step::Places(before)]);
        }
    }

    /// Changes the index, here at once and then in the file. Answers what it held before.
    fn set_places(
        &mut self,
        changes: BTreeMap<String, Option<Place>>,
        cx: &mut Context<Self>,
    ) -> BTreeMap<String, Option<Place>> {
        let Some(detail) = &mut self.canvas.detail else {
            return BTreeMap::new();
        };
        if let Some(problem) = &detail.index.problem {
            self.canvas_editor.error = Some(format!("Frames cannot be moved: {problem}"));
            // The board already shows them moved.
            self.live.resync();
            cx.notify();
            return BTreeMap::new();
        }
        if detail.deck.is_some() {
            // Slides lie nowhere, they follow each other.
            return BTreeMap::new();
        }
        let mut before = BTreeMap::new();
        for (key, place) in &changes {
            let old = match place {
                Some(place) => detail.index.places.insert(key.clone(), *place),
                None => detail.index.places.remove(key),
            };
            if old != *place {
                before.insert(key.clone(), old);
            }
        }
        if !before.is_empty() {
            self.canvas_editor.epoch += 1;
            self.canvas_editor.places.waiting.extend(changes);
            self.save_places(cx);
        }
        cx.notify();
        before
    }

    /// Writes the moves that wait, all at once; those made meanwhile go next.
    pub(super) fn save_places(&mut self, cx: &mut Context<Self>) {
        let places = &mut self.canvas_editor.places;
        if places.saving || places.waiting.is_empty() || self.detached_reason.is_some() {
            return;
        }
        #[cfg(feature = "visual-snapshot")]
        if self.canvas_editor.fixture {
            places.waiting.clear();
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let changes = std::mem::take(&mut self.canvas_editor.places.waiting);
        self.canvas_editor.places.saving = true;
        let (space, canvas, epoch) = (self.space_id.clone(), self.path.clone(), self.path_epoch);
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_place_frames(&space, &canvas, changes).await },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                this.canvas_editor.places.saving = false;
                this.canvas_editor.epoch += 1;
                if let Err(err) = result {
                    this.canvas_editor.error = Some(format!(
                        "Could not keep where the frames are: {}",
                        err.message
                    ));
                    this.stay();
                }
                this.save_places(cx);
                if this.canvas_editor.pending_selection.is_some() {
                    // Frames made meanwhile wait to be listed.
                    this.load_canvas(cx);
                }
                this.leave_if_saved(cx);
            },
        );
    }

    // ---- Frames ----

    pub(super) fn canvas_is_creating(&self) -> bool {
        self.canvas_editor.creating
    }

    pub(super) fn create_canvas_frame(&mut self, cx: &mut Context<Self>) {
        if self.canvas.deck().is_some() {
            return self.create_slide(cx);
        }
        let folder = self
            .canvas
            .page()
            .map(|page| page.folder.clone())
            .unwrap_or_default();
        let parent = match folder.as_str() {
            "" => self.path.clone(),
            folder => format!("{}/{folder}", self.path),
        };
        // The app draws only drawings itself.
        let (kind, text) = if self.live.runs() {
            ("html", self.new_page())
        } else {
            ("svg", NEW_DRAWING.to_owned())
        };
        let path = self.free_number(&format!("{parent}/Frame"), kind);
        self.make_frames(vec![(path, text, None)], cx);
    }

    /// `Frame 1.html`, or the first number that is free.
    pub(super) fn free_number(&self, name: &str, kind: &str) -> String {
        let taken = self.frame_names();
        (1..)
            .map(|n| format!("{name} {n}.{kind}"))
            .find(|path| !taken.contains(&path.to_lowercase()))
            .expect("the names never run out")
    }

    /// An empty page with what the frames beside it share.
    fn new_page(&self) -> String {
        self.with_shared_links(NEW_PAGE)
    }

    /// The page with the links that the frames beside it have in common.
    pub(super) fn with_shared_links(&self, page: &str) -> String {
        let frames = self.canvas.page().map(|page| page.frames.as_slice());
        let links: Vec<_> = frames
            .unwrap_or_default()
            .iter()
            .filter_map(|frame| {
                let parsed = self.canvas.parsed(frame)?;
                Some((frame.path.as_str(), parsed.links.as_slice()))
            })
            .collect();
        let tags: String = shared::common_links(&links)
            .iter()
            .map(|tag| format!("{tag}\n"))
            .collect();
        page.replace("</head>", &format!("{tags}</head>"))
    }

    /// Makes copies of frames where the user dropped them.
    pub(super) fn copy_frames(&mut self, puts: &[Put], cx: &mut Context<Self>) {
        let mut taken = self.frame_names();
        let mut made = Vec::new();
        for put in puts {
            let Ok(source) = self.canvas_source(&put.path) else {
                continue;
            };
            let path = free_name(&put.path, &taken);
            taken.insert(path.to_lowercase());
            let place = Place {
                x: put.x,
                y: put.y,
                size: self.kept_place(&put.path).and_then(|place| place.size),
            };
            made.push((path, source.to_owned(), Some(place)));
        }
        self.make_frames(made, cx);
    }

    /// Copies the picked frames to the first free room at their right.
    fn duplicate_frames(&mut self, cx: &mut Context<Self>) {
        if self.canvas.deck().is_some() {
            return self.duplicate_slide(cx);
        }
        let picked = self.canvas.picked_frames();
        let shown = self.canvas.placed();
        let left = picked.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let right = |p: &PlacedFrame| p.x + p.size.width;
        let over = |p: &PlacedFrame, by: f64| {
            shown.iter().find(|other| {
                p.x + by < right(other)
                    && other.x < right(p) + by
                    && p.y < other.y + other.size.height
                    && other.y < p.y + p.size.height
            })
        };
        let mut by = picked.iter().map(&right).fold(left, f64::max) - left + FRAME_GAP;
        while let Some((p, other)) = picked
            .iter()
            .find_map(|p| over(p, by).map(|other| (p, other)))
        {
            by = right(other) + FRAME_GAP - p.x;
        }
        let puts: Vec<_> = picked
            .iter()
            .map(|p| Put {
                path: p.frame.path.clone(),
                x: p.x + by,
                y: p.y,
                w: p.size.width,
                h: p.size.height,
                sized: false,
            })
            .collect();
        self.copy_frames(&puts, cx);
    }

    fn make_frames(
        &mut self,
        frames: Vec<(String, String, Option<Place>)>,
        cx: &mut Context<Self>,
    ) {
        if frames.is_empty() || self.detached_reason.is_some() || self.canvas_editor.creating {
            return;
        }
        let mut steps: Vec<_> = frames
            .iter()
            .map(|(path, ..)| Step::Made { path: path.clone() })
            .collect();
        let mut places = BTreeMap::new();
        for (path, _, place) in &frames {
            if let Some(place) = place {
                places.insert(self.index_key(path).to_owned(), Some(*place));
            }
        }
        if !places.is_empty() {
            // The frames that stay keep the places they have on screen.
            places.extend(
                board::places(&self.canvas.placed(), |path| self.kept_place(path), &[])
                    .into_iter()
                    .map(|(path, place)| (self.index_key(&path).to_owned(), Some(place))),
            );
            let before = self.set_places(places, cx);
            steps.push(Step::Places(before));
        }
        let files = frames
            .into_iter()
            .map(|(path, source, _)| (path, source))
            .collect();
        self.write_frames(files, steps, cx);
    }

    /// Makes the files, then picks them on the board. `steps` go back over it; there are none
    /// when that is already known.
    pub(super) fn write_frames(
        &mut self,
        files: Vec<(String, String)>,
        steps: Vec<Step>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api(cx) else { return };
        self.canvas_editor.creating = true;
        self.canvas_editor.epoch += 1;
        let (space, epoch) = (self.space_id.clone(), self.path_epoch);
        let paths: Vec<_> = files.iter().map(|(path, _)| path.clone()).collect();
        let folder = index::key(&self.path, &paths[0]);
        let folder = folder.rsplit_once('/').map_or("", |(folder, _)| folder);
        let folder = folder.to_owned();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                for (path, source) in files {
                    api.space_create_text(&space, &path, source).await?;
                }
                Ok::<_, crate::client::ApiError>(())
            },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                this.canvas_editor.creating = false;
                this.canvas_editor.epoch += 1;
                match result {
                    Ok(()) => {
                        this.canvas_editor.error = None;
                        if !steps.is_empty() {
                            this.canvas_editor.history.record(steps);
                        }
                        this.canvas_editor.pending_selection = Some((folder, paths));
                    }
                    Err(err) => this.canvas_editor.error = Some(err.message),
                }
                this.load_canvas(cx);
            },
        );
    }

    /// Takes frames off the canvas. `Undo` puts them back.
    pub(super) fn remove_frames(&mut self, paths: &[String], cx: &mut Context<Self>) -> Vec<Step> {
        let Some(api) = self.api(cx) else {
            return Vec::new();
        };
        let mut steps = Vec::new();
        let mut gone = Vec::new();
        for path in paths {
            // A frame that could not be read could not be put back either.
            let Ok(source) = self.canvas_source(path).map(str::to_owned) else {
                let held = self
                    .canvas_frame(path)
                    .and_then(|frame| self.canvas.frames.get(&frame_key(frame)));
                let name = file_name(path);
                self.canvas_editor.error = Some(match held {
                    Some(FrameContent::Loading) => format!("Wait until {name} is read."),
                    _ => format!("{name} cannot be read, so it stays. Delete it in Finder."),
                });
                continue;
            };
            if self.canvas_editor.has_draft(path) {
                self.canvas_editor.error =
                    Some(format!("Wait until {} is saved.", file_name(path)));
                continue;
            }
            steps.push(Step::Gone {
                path: path.clone(),
                source,
            });
            gone.push(path.clone());
        }
        if gone.is_empty() {
            cx.notify();
            return steps;
        }
        // The frames that stay keep their places when automatic rows would close up.
        let mut places: BTreeMap<_, _> =
            board::places(&self.canvas.placed(), |path| self.kept_place(path), &[])
                .into_iter()
                .map(|(path, place)| (self.index_key(&path).to_owned(), Some(place)))
                .collect();
        for path in &gone {
            places.insert(self.index_key(path).to_owned(), None);
        }
        if self.canvas.deck().is_some() {
            steps.extend(self.unlist_slides(&gone, cx));
        } else {
            let before = self.set_places(places, cx);
            steps.push(Step::Places(before));
        }
        let was = self.canvas.slide_number();
        for page in self.canvas.detail.iter_mut().flat_map(|d| &mut d.pages) {
            page.frames.retain(|frame| !gone.contains(&frame.path));
        }
        self.canvas.select_frame(None);
        self.canvas.stay_on_a_slide(was);
        if self.canvas.slide.is_some() {
            self.canvas.select_frame(self.canvas.slide.clone());
        }
        self.live.let_go();
        self.canvas_editor.creating = true;
        self.canvas_editor.epoch += 1;
        let (space, epoch) = (self.space_id.clone(), self.path_epoch);
        spawn_api(
            &self.app_state,
            cx,
            async move {
                for path in gone {
                    api.space_delete_entry(&space, &path).await?;
                }
                Ok::<_, crate::client::ApiError>(())
            },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                this.canvas_editor.creating = false;
                this.canvas_editor.epoch += 1;
                if let Err(err) = result {
                    this.canvas_editor.error = Some(err.message);
                }
                this.load_canvas(cx);
            },
        );
        self.sync_selection(cx);
        cx.notify();
        steps
    }

    // ---- What the user asks of whatever is picked ----

    /// The picked element, as the running board names it.
    fn picked_element(&self) -> Option<(String, usize, FrameKind)> {
        let (path, info) = self.live.element()?;
        let kind = self.canvas_frame(path)?.kind;
        Some((path.to_owned(), info.node, kind))
    }

    fn edit_element(
        &mut self,
        edit: fn(&str, FrameKind, usize) -> Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some((path, node, kind)) = self.picked_element() else {
            return;
        };
        self.canvas_editor.history.part();
        if let Some((script, node)) = self.canvas_editor.shared.script_of(node) {
            let script = script.to_owned();
            let change =
                |js: &str| parts::edit(js, node, |text, node| edit(text, FrameKind::Html, node));
            match self.change_shared(&script, "", change, cx) {
                Ok(step) => {
                    self.canvas_editor
                        .history
                        .record(step.into_iter().collect());
                    self.live.let_go();
                }
                Err(error) => self.canvas_editor.error = Some(error),
            }
            return cx.notify();
        }
        let result = self
            .canvas_source(&path)
            .and_then(|source| edit(source, kind, node))
            .and_then(|source| {
                let layer = None;
                self.change_canvas(&path, Snapshot { source, layer }, true, cx)
            });
        if result.is_ok() {
            self.live.let_go();
        }
        self.canvas_editor.error = result.err();
        cx.notify();
    }

    pub(super) fn delete_picked(&mut self, cx: &mut Context<Self>) {
        if !self.live.runs() {
            return self.delete_canvas_layer(cx);
        }
        if self.live.element().is_some() {
            return self.edit_element(markup::delete, cx);
        }
        if self.canvas_editor.creating {
            return;
        }
        let paths: Vec<_> = self
            .canvas
            .picked_frames()
            .into_iter()
            .map(|placed| placed.frame.path)
            .collect();
        let steps = self.remove_frames(&paths, cx);
        if !steps.is_empty() {
            self.canvas_editor.history.record(steps);
        }
    }

    pub(super) fn duplicate_picked(&mut self, cx: &mut Context<Self>) {
        if self.live.element().is_some() {
            return self.edit_element(markup::duplicate, cx);
        }
        self.duplicate_frames(cx);
    }

    // ---- Steps back and forward ----

    pub(super) fn canvas_can_undo(&self, redo: bool) -> bool {
        self.canvas_editor.history.can_step(redo) && !self.canvas_editor.creating
    }

    pub(in super::super) fn canvas_undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if !self.canvas_can_undo(redo) {
            return;
        }
        let Some(steps) = self.canvas_editor.history.take(redo) else {
            return;
        };
        self.canvas_editor.versions_of_frame.close();
        let mut back = Vec::new();
        let mut make = Vec::new();
        let mut remove = Vec::new();
        for step in steps {
            match step {
                Step::Text {
                    path,
                    source,
                    layer,
                } => {
                    let current = match self.canvas_source(&path) {
                        Ok(current) => current.to_owned(),
                        Err(error) => {
                            self.canvas_editor.error = Some(error);
                            continue;
                        }
                    };
                    let before = self.canvas.selected_layer.clone();
                    let next = Snapshot { source, layer };
                    match self.change_canvas(&path, next, false, cx) {
                        Ok(()) => back.push(Step::Text {
                            path,
                            source: current,
                            layer: before,
                        }),
                        Err(error) => self.canvas_editor.error = Some(error),
                    }
                }
                Step::Shared { path, part, source } => {
                    match self.change_shared(&path, &part, |_| Ok(source), cx) {
                        Ok(step) => back.extend(step),
                        Err(error) => self.canvas_editor.error = Some(error),
                    }
                }
                Step::Places(places) => {
                    let before = self.set_places(places, cx);
                    back.push(Step::Places(before));
                }
                Step::Slides { from, to } => back.extend(self.change_slides(&from, &to, cx)),
                Step::Made { path } => remove.push(path),
                Step::Gone { path, source } => {
                    back.push(Step::Made { path: path.clone() });
                    make.push((path, source));
                }
            }
        }
        if !remove.is_empty() {
            // The places came back with their own step.
            for step in self.remove_frames(&remove, cx) {
                match step {
                    Step::Places(gone) => match back.iter_mut().find_map(|step| match step {
                        Step::Places(places) => Some(places),
                        _ => None,
                    }) {
                        Some(places) => {
                            for (key, place) in gone {
                                places.entry(key).or_insert(place);
                            }
                        }
                        None => back.push(Step::Places(gone)),
                    },
                    step => back.push(step),
                }
            }
        }
        if !make.is_empty() {
            self.write_frames(make, Vec::new(), cx);
        }
        self.live.let_go();
        if !back.is_empty() {
            self.canvas_editor.history.put(redo, back);
        }
        cx.notify();
    }

    /// The frame's text is in, whatever became of its drawing.
    pub(super) fn is_frame_read(&self, placed: &PlacedFrame) -> bool {
        !matches!(
            self.canvas.frames.get(&frame_key(&placed.frame)),
            None | Some(FrameContent::Loading)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &str) -> Step {
        Step::Text {
            path: path.into(),
            source: "x".into(),
            layer: None,
        }
    }

    fn moved(key: &str) -> Vec<Step> {
        vec![Step::Places(BTreeMap::from([(key.to_owned(), None)]))]
    }

    // Failure case: undo brings back a frame's text from before a bot changed it, and the bot's
    // work is lost.
    #[test]
    fn history_forget_drops_steps_for_externally_modified_frame() {
        let mut history = History::default();
        history.record(vec![text("a")]);
        history.record(vec![text("b")]);
        history.record(moved("a"));
        history.forget("a");
        assert_eq!(history.before.len(), 2);
        history.forget("b");
        assert!(history.can_step(false));
        history.take(false);
        assert!(!history.can_step(false));
    }

    #[test]
    fn history_coalesces_consecutive_moves_and_clears_redo_on_new_edit() {
        let mut history = History::default();
        for _ in 0..5 {
            history.record(moved("a"));
        }
        assert_eq!(history.before.len(), 1);
        history.record(moved("b"));
        history.record(vec![text("b")]);
        history.record(moved("b"));
        assert_eq!(history.before.len(), 4);
        let step = history.take(false).unwrap();
        history.put(false, step);
        assert!(history.can_step(true));
        history.record(vec![text("b")]);
        assert!(!history.can_step(true));
    }

    // Failure case: dragging a color to its place leaves dozens of steps, and undo crawls back
    // through every shade.
    #[test]
    fn history_coalesces_consecutive_edits_to_same_layer() {
        let change = |path: &str, layer: &str| {
            vec![Step::Text {
                path: path.into(),
                source: String::new(),
                layer: Some(layer.into()),
            }]
        };
        let mut history = History::default();
        for _ in 0..5 {
            history.record(change("a", "title"));
        }
        assert_eq!(history.before.len(), 1);
        history.record(change("a", "button"));
        history.record(change("b", "button"));
        assert_eq!(history.before.len(), 3);
    }

    #[test]
    fn free_name_picks_next_available_suffix_case_insensitively() {
        let taken = ["a.canvas/login.html", "a.canvas/login 2.html"].map(str::to_owned);
        let taken = HashSet::from(taken);
        assert_eq!(
            free_name("A.canvas/Login.html", &taken),
            "A.canvas/Login 3.html"
        );
        assert_eq!(
            free_name("A.canvas/Login 2.html", &taken),
            "A.canvas/Login 3.html"
        );
        assert_eq!(free_name("A.canvas/New.svg", &taken), "A.canvas/New.svg");
    }
}
