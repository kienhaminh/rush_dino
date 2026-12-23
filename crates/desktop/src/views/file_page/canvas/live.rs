//! The canvas while its frames run: what the board in the web view is told, and what happens on
//! what it says. The web view itself is in `running.rs`, on macOS only; elsewhere the board is
//! drawn by the app and this stays idle.
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use gpui::Context;
use serde_json::json;

use super::editor::Snapshot;
use super::{FilePage, Panel, spawn_api};
use crate::models::canvas::board::{Command, Edit, Field, Info, Said, View};
use crate::models::canvas::{
    CanvasFrame, DEFAULT_ZOOM, FrameContent, FrameKind, MAX_FRAME_BYTES, find_layer, frame_key,
    index, layer_at, markup, parts,
};
use crate::theme::RushTheme;
use crate::web_page::{self, LookAt, PageSource, css};

/// A frame that takes longer than this to start holds up the others.
const START_LIMIT: Duration = Duration::from_secs(8);
/// How many times in a row the board may leave a question open before it starts over.
const SILENCES: u32 = 4;
/// Stops this close together are one trouble.
const STOPS_WITHIN: Duration = Duration::from_secs(60);
const MOST_STOPS: u32 = 3;
/// Pictures of frames drawn at once, and how large beside the frame: they are seen from far.
const PICTURES_AT_ONCE: usize = 2;
const PICTURE_SCALE: f64 = 0.4;
const PICTURE_SETTLE: Duration = Duration::from_millis(150);

/// A frame as the board runs it.
struct Run {
    /// The host its page is served from, which makes it an origin of its own.
    host: String,
    /// Goes up when the frame must load again. The board's edits name the one they were made in.
    rev: u64,
    /// Goes up when it looks different, also when only a stylesheet of it changed.
    look: u64,
    text: String,
    /// What the load before this one ended with.
    before: String,
    /// It loads again even if its text stays as it is.
    again: bool,
}

/// Pictures the board asked for, to show frames from far.
#[derive(Default)]
struct Pictures {
    wanted: Vec<String>,
    drawing: BTreeSet<String>,
}

/// The state of the running board.
#[derive(Default)]
pub(in super::super) struct Live {
    #[cfg(target_os = "macos")]
    pub(super) web: Option<super::running::Web>,
    #[cfg(target_os = "macos")]
    pub(super) starting: bool,
    /// Tests stand in for the web view, and read what it was told.
    #[cfg(all(test, feature = "visual-snapshot"))]
    pub(super) stand_in: Option<Vec<String>>,
    /// The board's script is there to be told things.
    ready: bool,
    /// A fixture's frames are drawn by the app.
    #[cfg(feature = "visual-snapshot")]
    drawn: bool,
    /// Why frames do not run here, when they should. The app then draws them itself.
    pub(super) failed: Option<String>,
    pub(super) view: Option<View>,
    runs: HashMap<String, Run>,
    /// What the board was last told of the frames, of the colors.
    told: String,
    theme: String,
    /// The page whose frames the view was set to show.
    fitted: Option<String>,
    /// The app picked something the board does not know of yet.
    pick: bool,
    /// The frame it picked may lie out of sight.
    pub(super) reveal: bool,
    element: Option<(String, Info)>,
    /// The pointer goes to the frames instead of the board.
    pub(super) using: bool,
    boxes: HashMap<(String, usize), [f64; 4]>,
    asked_boxes: BTreeSet<(String, usize, u64)>,
    /// The frame that is starting now, and how many have started so far.
    pub(super) loading: Option<String>,
    pub(super) started: u64,
    /// Frames that never finished starting, with the text they had then.
    stuck: HashMap<String, String>,
    /// What went wrong in the frames that run.
    problems: Vec<String>,
    pub(super) problems_hidden: bool,
    /// How often the board was asked whether it is there since it last said anything.
    silent: u32,
    /// The canvas is off the screen, where frames may take their time.
    hidden: bool,
    /// How often the board stopped in a row, and when it last did.
    stops: u32,
    stopped: Option<Instant>,
    pictures: Pictures,
    /// Something of the app lies over the board and goes along with it.
    pub(super) followed: bool,
}

impl Live {
    /// Whether frames run here, or are about to.
    pub(super) fn runs(&self) -> bool {
        #[cfg(all(test, feature = "visual-snapshot"))]
        if self.stand_in.is_some() {
            return true;
        }
        #[cfg(feature = "visual-snapshot")]
        if self.drawn {
            return false;
        }
        web_page::RUNS && self.failed.is_none()
    }

    #[cfg(feature = "visual-snapshot")]
    pub(in super::super) fn draw_only(&mut self) {
        self.drawn = true;
    }

    pub(super) fn zoom(&self) -> f64 {
        self.view.map_or(DEFAULT_ZOOM, |view| view.z)
    }

    /// The picked element and the frame it is in.
    pub(super) fn element(&self) -> Option<(&str, &Info)> {
        self.element
            .as_ref()
            .map(|(path, info)| (path.as_str(), info))
    }

    /// The app changed what is picked, and tells the board with the frames.
    pub(super) fn let_go(&mut self) {
        self.element = None;
        self.pick = true;
    }

    /// The board shows something the canvas does not hold, so it is told of the frames again.
    pub(super) fn resync(&mut self) {
        self.told.clear();
    }

    pub(super) fn tell(&mut self, what: &str, with: &serde_json::Value) {
        let script = format!("board.{what}({with})");
        #[cfg(all(test, feature = "visual-snapshot"))]
        if let Some(told) = &mut self.stand_in {
            told.push(script);
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(web) = &self.web {
            web.page.run(&script);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = script;
    }

    /// Gives a frame's page its text, at the address the answer names.
    fn serve(&mut self, path: &str, kind: FrameKind, text: &str) {
        let run = self.runs.entry(path.to_owned()).or_insert_with(|| Run {
            host: uuid::Uuid::new_v4().to_string(),
            rev: 0,
            look: 0,
            text: String::new(),
            before: String::new(),
            again: false,
        });
        if run.rev > 0 && run.text == text && !run.again {
            return;
        }
        run.again = false;
        run.rev += 1;
        run.look += 1;
        run.before = std::mem::replace(&mut run.text, text.to_owned());
        let host = run.host.clone();
        self.put(&host, path, markup::running(text, kind).as_bytes());
    }

    /// The frame holds `text` already, as its page changed itself. It gets it when it loads again.
    fn keep(&mut self, path: &str, kind: FrameKind, text: &str) {
        let Some(run) = self.runs.get_mut(path) else {
            return;
        };
        text.clone_into(&mut run.text);
        let host = run.host.clone();
        self.put(&host, path, markup::running(text, kind).as_bytes());
    }

    /// Whether text written in the load before this one still has its place in the frame. Its
    /// words are compared when it is written.
    fn still_there(&self, edit: &Edit, kind: FrameKind) -> bool {
        edit.is_only_words()
            && self.runs.get(&edit.path).is_some_and(|run| {
                edit.rev + 1 == run.rev
                    && markup::count(&run.before, kind) == markup::count(&run.text, kind)
            })
    }

    /// Makes the frame load again even if its text stays as it is.
    pub(super) fn reload(&mut self, path: &str) {
        if let Some(run) = self.runs.get_mut(path) {
            run.again = true;
        }
    }

    /// A stylesheet of these frames changed, so pictures of them are of no use.
    pub(super) fn restyled(&mut self, paths: &[String]) {
        for (path, run) in &mut self.runs {
            run.look += u64::from(paths.contains(path));
        }
    }

    /// The frames that asked for this file since they loaded.
    pub(super) fn frames_that_loaded(&self, file: &str) -> Vec<String> {
        #[cfg(target_os = "macos")]
        if let Some(web) = &self.web {
            let runs = self.runs.iter();
            return runs
                .filter(|(_, run)| web.page.asked_for(&run.host, file))
                .map(|(path, _)| path.clone())
                .collect();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = file;
        Vec::new()
    }

    /// Gives every frame that asks for `file` this text; `None` is what the file itself holds.
    pub(super) fn put_file(&mut self, file: &str, text: Option<&str>) {
        #[cfg(target_os = "macos")]
        if let Some(web) = &self.web {
            web.page.serve_file(file, text.map(str::as_bytes));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (file, text);
    }

    fn put(&self, host: &str, name: &str, content: &[u8]) {
        #[cfg(target_os = "macos")]
        if let Some(web) = &self.web {
            web.page.serve(host, name, content);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (host, name, content);
    }

    /// The web view is gone, with everything it was told.
    pub(super) fn end(&mut self) {
        let old = std::mem::take(self);
        *self = Self {
            #[cfg(all(test, feature = "visual-snapshot"))]
            stand_in: old.stand_in,
            failed: old.failed,
            stuck: old.stuck,
            // Timers of the old board must not take the new one for it.
            started: old.started,
            hidden: old.hidden,
            stops: old.stops,
            stopped: old.stopped,
            pick: true,
            ..Self::default()
        };
    }

    /// Whether to try once more after a stop.
    fn may_go_on(&mut self, now: Instant) -> bool {
        let again = self
            .stopped
            .is_some_and(|last| now.duration_since(last) < STOPS_WITHIN);
        self.stops = if again { self.stops + 1 } else { 1 };
        self.stopped = Some(now);
        self.stops < MOST_STOPS
    }

    /// Runs the frames again after they failed to.
    pub(super) fn try_again(&mut self) {
        *self = Self {
            #[cfg(all(test, feature = "visual-snapshot"))]
            stand_in: self.stand_in.take(),
            started: self.started,
            pick: true,
            ..Self::default()
        };
    }

    pub(super) fn is_stuck(&mut self, path: &str) {
        let text = self.runs.get(path).map(|run| run.text.clone());
        self.stuck.insert(path.to_owned(), text.unwrap_or_default());
    }

    pub(super) fn text_of(&self, path: &str) -> Option<&str> {
        self.runs.get(path).map(|run| run.text.as_str())
    }

    pub(super) fn rev_of(&self, path: &str) -> u64 {
        self.runs.get(path).map_or(0, |run| run.rev)
    }

    /// Where an element lies in its frame, once the board has said. It is asked at most once for
    /// each time the frame loads.
    pub(super) fn bounds_of(&mut self, path: &str, node: usize) -> Option<[f64; 4]> {
        let rev = self.rev_of(path);
        if self.ready && rev > 0 && self.asked_boxes.insert((path.to_owned(), node, rev)) {
            self.tell("boxes", &json!({ "path": path, "nodes": [node] }));
        }
        self.boxes.get(&(path.to_owned(), node)).copied()
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn problem(&mut self, problem: String) {
        if !self.problems.contains(&problem) {
            self.problems.push(problem);
            self.problems_hidden = false;
        }
    }

    pub(super) fn problems(&self) -> &[String] {
        if self.problems_hidden {
            &[]
        } else {
            &self.problems
        }
    }
}

impl Live {
    /// What stands in a frame's place when it cannot run.
    fn note(&self, frame: &CanvasFrame, content: Option<&FrameContent>) -> Option<&'static str> {
        if frame.bytes > MAX_FRAME_BYTES {
            return Some("This frame is over 1 MB, so it does not run here.");
        }
        match content {
            Some(FrameContent::Failed) => Some("This frame cannot be read."),
            Some(FrameContent::Ready { content, .. })
                if self.stuck.get(&frame.path) == Some(content) =>
            {
                Some("This frame never finishes loading. One of its scripts may never end.")
            }
            _ => None,
        }
    }
}

impl FilePage {
    /// Brings the board up to what the canvas holds. Called whenever the page draws.
    pub(super) fn tell_board(&mut self, rush: &RushTheme, cx: &mut Context<Self>) {
        if !self.live.ready {
            return;
        }
        let theme = json!({
            "ground": css(rush.sunken),
            "dots": css(rush.border),
            "accent": css(rush.accent),
            "on-accent": css(rush.on_accent),
            "label": css(rush.text_subtle),
            "guide": css(rush.danger),
        });
        let said = theme.to_string();
        if self.live.theme != said {
            self.live.theme = said;
            self.live.tell("theme", &theme);
        }
        let Some(page) = self.canvas.page().map(|page| page.folder.clone()) else {
            return;
        };
        let placed = self.canvas.placed();
        self.read_shared(&placed, cx);
        let mut frames = Vec::new();
        for placed in &placed {
            let frame = &placed.frame;
            let held = self.canvas.frames.get(&frame_key(frame));
            let note = self.live.note(frame, held);
            // A frame that is being read again goes on as it was.
            if let (Some(FrameContent::Ready { content, .. }), None) = (held, note)
                && !self.waits_for_shared(frame)
            {
                let earlier = self
                    .canvas_editor
                    .versions_of_frame
                    .earlier_text(&frame.path);
                let text = earlier.unwrap_or(content);
                self.live.serve(&frame.path, frame.kind, text);
            }
            let run = self.live.runs.get(&frame.path);
            frames.push(json!({
                "path": frame.path,
                "name": frame.name,
                "x": placed.x,
                "y": placed.y,
                "w": placed.size.width,
                "h": placed.size.height,
                "html": frame.kind == FrameKind::Html,
                "note": note,
                "rev": run.map_or(0, |run| run.rev),
                "look": run.map_or(0, |run| run.look),
                "url": run.map(|run| {
                    let name = web_page::encoded(&frame.path);
                    format!("rushpage://{}/{name}?r={}", run.host, run.rev)
                }),
            }));
        }
        // The first look at a page shows all of it, once its frames are as large as they get.
        let fit = self.live.fitted.as_ref() != Some(&page)
            && !placed.is_empty()
            && placed.iter().all(|placed| self.is_frame_read(placed));
        let list = json!({ "frames": frames, "fit": fit });
        let said = format!("{page}{list}");
        if fit || self.live.told != said {
            if fit {
                self.live.fitted = Some(page);
            }
            self.live.told = said;
            self.live.tell("sync", &list);
        }
        if std::mem::take(&mut self.live.pick) {
            let reveal = std::mem::take(&mut self.live.reveal);
            self.tell_pick(reveal);
        }
    }

    /// Picks on the board what is picked in the canvas.
    pub(super) fn tell_pick(&mut self, reveal: bool) {
        let Some(frame) = self.canvas.selected_frame.clone() else {
            self.live.tell("select", &json!({ "frames": [] }));
            return;
        };
        let node = self.canvas.selected_layer.as_ref().and_then(|id| {
            let parsed = self.canvas.parsed(self.canvas_frame(&frame)?)?;
            Some(find_layer(&parsed.layers, id)?.node)
        });
        let mut frames = vec![frame];
        frames.extend(self.canvas.more_frames.iter().cloned());
        self.live.tell(
            "select",
            &json!({ "frames": frames, "node": node, "reveal": reveal }),
        );
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn board_said(&mut self, said: Said, cx: &mut Context<Self>) {
        self.live.silent = 0;
        match said {
            Said::Ready => {
                self.live.ready = true;
                self.live.pick = true;
                self.serve_scripts();
            }
            Said::Shown => {}
            Said::Alive => return,
            Said::Loading { path } => {
                self.live.started += 1;
                // What failed in the text it had before says nothing of this one.
                let name = format!("{}: ", index::key(&self.path, &path));
                self.live.problems.retain(|said| !said.starts_with(&name));
                self.live.loading = Some(path);
                self.watch_loading(cx);
                return;
            }
            Said::Loaded { path } => {
                if self.live.loading.as_ref() == Some(&path) {
                    self.live.loading = None;
                }
                // Its elements may lie elsewhere now.
                self.live.boxes.retain(|(of, _), _| *of != path);
                self.live.asked_boxes.retain(|(of, ..)| *of != path);
                if !self.live.followed {
                    return;
                }
            }
            Said::View(view) => {
                let zoomed = self.live.view.is_none_or(|before| before.z != view.z);
                self.live.view = Some(view);
                // A pan moves nothing of the app's but what follows the board.
                if !zoomed && !self.live.followed {
                    return;
                }
            }
            Said::Select { frames, path, info } => self.board_picked(frames, path, info, cx),
            Said::Place { places } => self.put_frames(&places, cx),
            Said::Copy { places } => self.copy_frames(&places, cx),
            Said::Edit(edit) => self.board_edited(&edit, cx),
            Said::Command { name } => match name {
                Command::Undo => self.canvas_undo(false, cx),
                Command::Redo => self.canvas_undo(true, cx),
                Command::Delete => self.delete_picked(cx),
                Command::Duplicate => self.duplicate_picked(cx),
                Command::StopUsing => self.use_frames(false, cx),
            },
            Said::Boxes { path, boxes } => {
                for (node, bounds) in boxes {
                    if let Some(bounds) = bounds {
                        self.live.boxes.insert((path.clone(), node), bounds);
                    }
                }
            }
            Said::Refused { fields } => {
                let names: Vec<_> = fields
                    .iter()
                    .filter_map(|name| Field::of_property(name))
                    .map(Field::label)
                    .collect();
                self.fields.error = Some(match names.as_slice() {
                    [] => "The frame does not take this value.".to_owned(),
                    names => format!("{} does not take this value.", names.join(", ")),
                });
            }
            Said::Pictures { paths } => self.draw_pictures(paths, cx),
            Said::Link { url } => crate::views::links::open_message_link(&url, cx),
            Said::Open { path } => self.open_from_frame(&path, cx),
        }
        cx.notify();
    }

    fn board_picked(
        &mut self,
        frames: Vec<String>,
        path: Option<String>,
        info: Option<Info>,
        cx: &mut Context<Self>,
    ) {
        self.canvas.select_frames(frames);
        self.live.element = path.zip(info);
        self.canvas.selected_layer = self.live.element().and_then(|(path, info)| {
            let parsed = self.canvas.parsed(self.canvas_frame(path)?)?;
            Some(layer_at(&parsed.layers, &info.chain)?.id.clone())
        });
        // Whoever is talking to the team goes on talking about what they pick.
        let talking = self.canvas_panel_open() && self.canvas_editor.panel == Panel::Team;
        if self.live.element.is_some() && !talking {
            self.show_canvas_properties(cx);
        }
        self.load_frame_versions(cx);
        self.sync_selection(cx);
    }

    /// Writes into the file what the user changed in the running frame.
    fn board_edited(&mut self, edit: &Edit, cx: &mut Context<Self>) {
        let late = self.live.rev_of(&edit.path) != edit.rev;
        if let Err(error) = self.apply_board_edit(edit, late, cx) {
            self.canvas_editor.error = Some(error);
            if !late {
                // The running frame shows the edit, so it starts over from the file.
                self.live.reload(&edit.path);
                self.live.pick = true;
            }
        }
    }

    /// `late` when the frame changed after the user began the edit.
    fn apply_board_edit(
        &mut self,
        edit: &Edit,
        late: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let kind = self.canvas_frame(&edit.path).map(|frame| frame.kind);
        let kind = kind.ok_or("This frame is no longer in the canvas.")?;
        if edit.nodes().any(|node| node >= parts::APART) {
            return self.apply_part_edit(edit, late, cx);
        }
        let source = self.canvas_source(&edit.path)?;
        if self.live.text_of(&edit.path) != Some(source)
            || (late && !self.live.still_there(edit, kind))
        {
            return Err("This frame changed meanwhile. Try again.".into());
        }
        let (next, moved) = edit.apply(source, kind)?;
        // The names the board has for the elements hold while there are as many, in one order.
        let same = moved.is_none() && markup::count(source, kind) == markup::count(&next, kind);
        let layer = self.canvas.selected_layer.clone();
        self.change_canvas(
            &edit.path,
            Snapshot {
                source: next.clone(),
                layer,
            },
            true,
            cx,
        )?;
        if let Some(node) = moved {
            self.canvas.selected_layer = self
                .canvas_frame(&edit.path)
                .and_then(|frame| self.canvas.parsed(frame))
                .and_then(|parsed| layer_at(&parsed.layers, &[node]))
                .map(|layer| layer.id.clone());
            self.live.pick = true;
        }
        if same && !late {
            self.live.keep(&edit.path, kind, &next);
        }
        Ok(())
    }

    /// Lets the pointer into the frames, to try them, or takes it back for the board.
    pub(super) fn use_frames(&mut self, on: bool, cx: &mut Context<Self>) {
        self.live.using = on;
        self.live.tell("use", &json!(on));
        cx.notify();
    }

    /// A frame's link leads to another file of the Space: a frame of another page here, or one
    /// that opens on its own.
    fn open_from_frame(&mut self, full: &str, cx: &mut Context<Self>) {
        let page = self.canvas.detail.iter().flat_map(|detail| &detail.pages);
        let page = page
            .filter(|page| page.frames.iter().any(|frame| frame.path == full))
            .map(|page| page.folder.clone())
            .next();
        if let Some(folder) = page {
            self.select_page(folder, cx);
            self.select_frame(Some(full.to_owned()), cx);
            return;
        }
        let there = self
            .api(cx)
            .and_then(|api| api.local_space_path(&self.space_id, full).ok())
            .is_some_and(|file| file.is_file());
        if there {
            let space = self.space_id.clone();
            self.app_state
                .update(cx, |state, cx| state.open_file(&space, full, cx));
        } else {
            self.canvas_editor.error = Some(format!("A link leads to {full}, which is not there."));
        }
    }

    // ---- When frames hold each other up ----

    /// Marks a frame that never finishes starting, which stops every other frame too.
    fn watch_loading(&mut self, cx: &mut Context<Self>) {
        let started = self.live.started;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(START_LIMIT).await;
            let _ = this.update(cx, |this, cx| {
                if this.live.started != started || this.live.hidden {
                    return;
                }
                if this.live.loading.is_some() {
                    this.board_stopped(cx);
                }
            });
        })
        .detach();
    }

    /// Asks the board whether it is there, every time the file is read again.
    pub(in super::super) fn check_board(&mut self, cx: &mut Context<Self>) {
        if !self.live.ready || self.live.hidden {
            return;
        }
        if self.live.silent >= SILENCES {
            self.board_stopped(cx);
            return;
        }
        self.live.silent += 1;
        self.live.tell("ping", &json!({}));
    }

    /// The board does nothing any more. It starts over, without the frame that was starting.
    pub(super) fn board_stopped(&mut self, cx: &mut Context<Self>) {
        let blamed = self.live.loading.clone();
        if let Some(path) = &blamed {
            self.live.is_stuck(path);
        }
        if !self.live.may_go_on(Instant::now()) && blamed.is_none() {
            self.live.failed =
                Some("The frames keep stopping, so they are shown as pictures.".to_owned());
        }
        self.live.end();
        self.draw_next(cx);
        cx.notify();
    }

    /// The canvas left the screen, or is back.
    pub(in super::super) fn hide_board(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.live.hidden == hidden {
            return;
        }
        self.live.hidden = hidden;
        self.live.silent = 0;
        #[cfg(target_os = "macos")]
        if let Some(web) = &self.live.web {
            web.page.quiet(hidden);
        }
        if !hidden && self.live.loading.is_some() {
            self.watch_loading(cx);
        }
    }

    // ---- Pictures of frames ----

    fn draw_pictures(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.live.pictures.wanted = paths;
        self.draw_next_pictures(cx);
    }

    fn draw_next_pictures(&mut self, cx: &mut Context<Self>) {
        while self.live.pictures.drawing.len() < PICTURES_AT_ONCE {
            let Pictures { wanted, drawing } = &mut self.live.pictures;
            let Some(at) = wanted.iter().position(|path| !drawing.contains(path)) else {
                return;
            };
            let path = wanted.remove(at);
            let Some((host, look)) = self.live.runs.get(&path).map(|r| (r.host.clone(), r.look))
            else {
                continue;
            };
            let Some(drawn) = self.draw_frame(&path, PICTURE_SCALE, PICTURE_SETTLE, cx) else {
                continue;
            };
            self.live.pictures.drawing.insert(path.clone());
            spawn_api(&self.app_state, cx, drawn, move |this, picture, cx| {
                // The board may have started over meanwhile, with other hosts.
                let Some(run) = this.live.runs.get(&path).filter(|run| run.host == host) else {
                    return;
                };
                let now = run.look;
                this.live.pictures.drawing.remove(&path);
                if now == look {
                    // It was asked for again while it was being drawn.
                    this.live.pictures.wanted.retain(|wanted| *wanted != path);
                }
                // A frame that cannot be drawn goes on running.
                let url = picture.ok().map(|png| {
                    let at = format!("picture-{host}");
                    this.live.put(&at, "picture.png", &png);
                    format!("rushpage://{at}/picture.png?r={look}")
                });
                this.live.tell(
                    "picture",
                    &json!({ "path": path, "look": look, "url": url }),
                );
                this.draw_next_pictures(cx);
            });
        }
    }

    /// Draws what a frame shows as a PNG, out of sight.
    fn draw_frame(
        &self,
        path: &str,
        scale: f64,
        settle: Duration,
        cx: &gpui::App,
    ) -> Option<impl Future<Output = Result<Vec<u8>, String>> + Send + 'static> {
        let api = self.api(cx)?;
        let frame = self
            .canvas
            .placed()
            .into_iter()
            .find(|p| p.frame.path == path)?;
        let text = markup::running(self.live.text_of(path)?, frame.frame.kind);
        let mut name = path.to_owned();
        if frame.frame.kind == FrameKind::Svg {
            // What runs is a page with the drawing in it.
            name.push_str(".html");
        }
        let files = api.canvas_files(&self.space_id);
        let at = LookAt {
            width: frame.size.width.round().max(1.0) as u32,
            height: frame.size.height.round().max(1.0) as u32,
            top: 0,
            scale,
            settle,
        };
        Some(async move {
            let files = files.map_err(|error| error.message)?;
            let frame = PageSource::frame(files, name);
            Ok(web_page::look(frame, text, at).await?.picture)
        })
    }

    /// Saves what the picked frame shows as a picture, twice as large as the frame.
    pub(super) fn export_frame(&mut self, window: &gpui::Window, cx: &mut Context<Self>) {
        let Some(path) = self.canvas.selected_frame.clone() else {
            return;
        };
        // A look is as sharp as the screen it is taken on.
        let scale = 2.0 / f64::from(window.scale_factor());
        let settle = LookAt::window(1, 1, 0).settle;
        let Some(drawn) = self.draw_frame(&path, scale, settle, cx) else {
            return;
        };
        self.canvas_editor.exporting = true;
        let folder = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        let name = format!("{}.png", crate::models::spaces::file_stem(&path));
        let choice = cx.prompt_for_new_path(&folder, Some(&name));
        let (send, picture) = futures::channel::oneshot::channel();
        spawn_api(&self.app_state, cx, drawn, move |_, picture, _| {
            let _ = send.send(picture);
        });
        cx.spawn(async move |this, cx| {
            let saved = async {
                let Ok(Ok(Some(file))) = choice.await else {
                    return Ok(());
                };
                let picture = picture
                    .await
                    .map_err(|_| "The app is closing.".to_owned())??;
                cx.background_executor()
                    .spawn(async move { std::fs::write(file, picture) })
                    .await
                    .map_err(|error| error.to_string())
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.canvas_editor.exporting = false;
                if let Err(error) = saved {
                    this.canvas_editor.error =
                        Some(format!("The frame could not be exported: {error}"));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// What tests on a real web view see and do.
#[cfg(feature = "visual-snapshot")]
impl FilePage {
    pub(in super::super) fn board_now(&self) -> Result<super::super::snapshot::Board, String> {
        if let Some(why) = &self.live.failed {
            return Err(why.clone());
        }
        let errors = [&self.canvas_editor.error, &self.fields.error];
        Ok(super::super::snapshot::Board {
            started: self.live.started,
            starting: self.live.loading.is_some(),
            view: self
                .live
                .view
                .map_or([0.0, 0.0, 1.0], |view| [view.x, view.y, view.z]),
            frames: self
                .canvas
                .picked_frames()
                .iter()
                .map(|placed| placed.frame.path.clone())
                .collect(),
            place: self.canvas_selection().and_then(|picked| picked.place),
            problems: self.live.problems.clone(),
            error: errors.into_iter().flatten().next().cloned(),
        })
    }

    pub(in super::super) fn run_on_board(&self, script: &str) {
        #[cfg(target_os = "macos")]
        if let Some(web) = &self.live.web {
            web.page.run(script);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = script;
    }

    pub(in super::super) fn commit_named(
        &mut self,
        label: &str,
        written: &str,
        cx: &mut Context<Self>,
    ) {
        let field = Field::ALL.into_iter().find(|field| field.label() == label);
        self.commit_field(field.expect("a field"), written.to_owned(), cx);
    }
}
