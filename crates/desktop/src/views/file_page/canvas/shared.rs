//! The stylesheets and scripts the frames of a canvas share: read beside them, changed from the
//! panel or on the board, and shown anew in every frame that links them.
use std::collections::BTreeMap;

use gpui::Context;
use serde_json::json;

use super::arrange::Step;
use super::{FilePage, spawn_api};
use crate::models::canvas::board::Edit;
use crate::models::canvas::shared::{Sheet, Token, resolve};
use crate::models::canvas::{CanvasFrame, FrameKind, PlacedFrame, markup, parts};
use crate::models::spaces::file_name;

/// The files the shown frames link, by their path in My Space.
#[derive(Default)]
pub(super) struct Shared {
    files: BTreeMap<String, File>,
}

#[derive(Default)]
struct File {
    held: Held,
    text: String,
    version: Option<String>,
    /// What a stylesheet names.
    sheet: Sheet,
    /// The name of the first element a script draws; 0 for a stylesheet.
    base: usize,
    saving: bool,
    /// Its elements are counted differently than in the frames that run.
    shifted: bool,
    /// How often the frames were given it anew.
    shown: u64,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Held {
    #[default]
    Reading,
    Ready,
    /// It is not there, or is no text of a size to change.
    Missing,
}

fn is_sheet(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".css")
}

impl File {
    fn hold(&mut self, path: &str, text: String) {
        if is_sheet(path) {
            self.sheet = Sheet::read(&text);
        }
        self.text = text;
    }
}

impl Shared {
    pub(super) fn is_saving(&self) -> bool {
        self.files.values().any(|file| file.saving)
    }

    #[cfg(feature = "visual-snapshot")]
    fn ready(&self, path: &str) -> Option<&File> {
        self.files.get(path).filter(|file| file.held == Held::Ready)
    }

    /// The script an element with this name is drawn by, and its place there.
    pub(super) fn script_of(&self, node: usize) -> Option<(&str, usize)> {
        let base = node / parts::APART * parts::APART;
        if base == 0 {
            return None;
        }
        let (path, _) = self.files.iter().find(|(_, file)| file.base == base)?;
        Some((path, node - base))
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn text(&self, path: &str) -> Option<&str> {
        self.ready(path).map(|file| file.text.as_str())
    }

    /// The sheet at `path`, after those it brings in.
    fn sheets<'a>(&'a self, path: &str, found: &mut Vec<(&'a str, &'a Sheet)>) {
        let Some((path, file)) = self.files.get_key_value(path) else {
            return;
        };
        if file.held != Held::Ready || found.iter().any(|(one, _)| one == path) || found.len() > 32
        {
            return;
        }
        let at = found.len();
        found.push((path, &file.sheet));
        for import in &file.sheet.imports {
            if let Some(import) = resolve(path, import) {
                self.sheets(&import, found);
            }
        }
        // What a sheet says itself goes over what it brings in.
        found[at..].rotate_left(1);
    }
}

impl FilePage {
    /// The files a frame links, as its file has them now.
    fn linked(&self, frame: &CanvasFrame) -> Vec<String> {
        let links = self.canvas.parsed(frame).map(|parsed| &parsed.links);
        let files = links.into_iter().flatten();
        files
            .filter_map(|link| resolve(&frame.path, &link.href))
            .collect()
    }

    /// Reads what the shown frames share, once.
    pub(super) fn read_shared(&mut self, placed: &[PlacedFrame], cx: &mut Context<Self>) {
        let mut wanted: Vec<_> = placed
            .iter()
            .flat_map(|placed| self.linked(&placed.frame))
            .collect();
        let files = &self.canvas_editor.shared.files;
        for (path, file) in files {
            let imports = file.sheet.imports.iter();
            wanted.extend(imports.filter_map(|import| resolve(path, import)));
        }
        wanted.sort();
        wanted.dedup();
        wanted.retain(|path| !files.contains_key(path));
        for path in wanted {
            let scripts = &self.canvas_editor.shared.files;
            let last = scripts.values().map(|file| file.base).max();
            let base = if is_sheet(&path) {
                0
            } else {
                last.unwrap_or_default() + parts::APART
            };
            let file = File {
                base,
                ..File::default()
            };
            self.canvas_editor.shared.files.insert(path.clone(), file);
            self.read_shared_file(path, cx);
        }
    }

    /// Whether a frame waits for a script it links: what that draws is named before it runs.
    pub(super) fn waits_for_shared(&self, frame: &CanvasFrame) -> bool {
        let files = &self.canvas_editor.shared.files;
        self.linked(frame).iter().any(|path| {
            let file = files.get(path);
            file.is_some_and(|file| file.held == Held::Reading && file.base > 0)
        })
    }

    fn read_shared_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let (space, epoch) = (self.space_id.clone(), self.path_epoch);
        let target = path.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&space, &target).await },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                let read = result
                    .ok()
                    .map(|read| read.file)
                    .filter(|file| !file.binary && !file.truncated)
                    .and_then(|file| Some((file.content?, file.modified_at?)));
                this.shared_file_read(&path, read, cx);
            },
        );
    }

    fn shared_file_read(
        &mut self,
        path: &str,
        read: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.canvas_editor.shared.files.get_mut(path) else {
            return;
        };
        if file.saving {
            // What is being saved is newer, or the save finds out that it is not.
            return;
        }
        let before = (file.held, file.text.clone());
        match read {
            Some((text, version)) => {
                file.held = Held::Ready;
                file.version = Some(version);
                file.hold(path, text);
            }
            None => {
                file.held = Held::Missing;
                file.hold(path, String::new());
            }
        }
        if before == (file.held, file.text.clone()) {
            return;
        }
        if before.0 == Held::Reading {
            self.serve_script(path);
            return;
        }
        self.canvas_editor.history.forget(path);
        self.show_shared(path, cx);
    }

    /// A file of the Space changed that is no frame. The frames that use it show it.
    pub(in super::super) fn canvas_file_changed(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        match self.canvas_editor.shared.files.get(path) {
            Some(file) if file.held == Held::Reading || file.saving => {}
            Some(_) => self.read_shared_file(path.to_owned(), cx),
            None => {
                let mut frames = self.live.frames_that_loaded(path);
                if self.is_deck() {
                    frames.extend(self.slides_that_name(path));
                }
                for frame in &frames {
                    self.live.reload(frame);
                }
                if !frames.is_empty() {
                    cx.notify();
                }
            }
        }
    }

    /// The slides whose text has the name of this file: those that never were on the stage have
    /// asked for nothing yet, but have a picture.
    fn slides_that_name(&self, path: &str) -> Vec<String> {
        let name = file_name(path);
        let names = [name.to_owned(), crate::runtime::sandbox::encoded(name)];
        let slides = self.canvas.slides().iter().filter(|slide| {
            let text = self.live.text_of(&slide.path);
            text.is_some_and(|text| names.iter().any(|name| text.contains(name)))
        });
        slides.map(|slide| slide.path.clone()).collect()
    }

    /// Gives a board that starts the scripts it has not been given.
    pub(super) fn serve_scripts(&mut self) {
        let paths: Vec<_> = self.canvas_editor.shared.files.keys().cloned().collect();
        for path in paths {
            self.serve_script(&path);
        }
    }

    /// Gives the frames a script with what it draws named for the board.
    fn serve_script(&mut self, path: &str) {
        let shared = &mut self.canvas_editor.shared;
        let Some(file) = shared.files.get_mut(path).filter(|file| file.base > 0) else {
            return;
        };
        file.shifted = false;
        let script = (file.held == Held::Ready && parts::draws(&file.text))
            .then(|| parts::named(&file.text, file.base));
        self.live.put_file(path, script.as_deref());
    }

    /// Shows a shared file anew where it is used: a stylesheet in the frames as they run, a script
    /// by loading them again.
    fn show_shared(&mut self, path: &str, cx: &mut Context<Self>) {
        self.serve_script(path);
        let shared = &mut self.canvas_editor.shared;
        let shown = shared.files.get_mut(path).map_or(0, |file| {
            file.shown += 1;
            file.shown
        });
        let pages = self.canvas.detail.iter().flat_map(|detail| &detail.pages);
        let frames: Vec<_> = pages.flat_map(|page| page.frames.clone()).collect();
        let loaded = self.live.frames_that_loaded(path);
        let (mut styled, mut again) = (Vec::new(), Vec::new());
        for frame in &frames {
            let links = self.linked(frame);
            if is_sheet(path) && links.iter().any(|link| link == path) {
                styled.push(frame.path.clone());
            } else if loaded.contains(&frame.path)
                || links.iter().any(|link| self.comes_with(link, path))
            {
                again.push(frame.path.clone());
            }
        }
        for frame in &again {
            self.live.reload(frame);
        }
        if !styled.is_empty() {
            self.live.restyled(&styled);
            self.live.tell(
                "restyle",
                &json!({ "paths": styled, "file": path, "n": shown }),
            );
        }
        cx.notify();
    }

    fn comes_with(&self, link: &str, path: &str) -> bool {
        let mut sheets = Vec::new();
        self.canvas_editor.shared.sheets(link, &mut sheets);
        link == path || sheets.iter().any(|(one, _)| *one == path)
    }

    // ---- Changes ----

    /// Changes a shared file, here at once and then on disk. Answers the step back, if anything
    /// changed. `part` names what changed, so changes in one go are one step.
    pub(super) fn change_shared(
        &mut self,
        path: &str,
        part: &str,
        change: impl FnOnce(&str) -> Result<String, String>,
        cx: &mut Context<Self>,
    ) -> Result<Option<Step>, String> {
        let file = self.canvas_editor.shared.files.get_mut(path);
        let file = file
            .filter(|file| file.held == Held::Ready)
            .ok_or_else(|| format!("{} cannot be read.", file_name(path)))?;
        let next = change(&file.text)?;
        if next == file.text {
            return Ok(None);
        }
        file.shifted |= file.base > 0 && parts::count(&next) != parts::count(&file.text);
        let source = std::mem::take(&mut file.text);
        file.hold(path, next);
        self.canvas_editor.error = None;
        self.save_shared(path, cx);
        cx.notify();
        Ok(Some(Step::Shared {
            path: path.to_owned(),
            part: part.to_owned(),
            source,
        }))
    }

    /// Writes the file; what changes meanwhile goes next. Frames show what the file holds, so
    /// they are told once it is written.
    fn save_shared(&mut self, path: &str, cx: &mut Context<Self>) {
        #[cfg(feature = "visual-snapshot")]
        if self.canvas_editor.fixture {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let Some(file) = self.canvas_editor.shared.files.get_mut(path) else {
            return;
        };
        if std::mem::replace(&mut file.saving, true) {
            return;
        }
        self.canvas_editor.epoch += 1;
        let (text, version) = (file.text.clone(), file.version.clone());
        let written = text.clone();
        let (space, epoch) = (self.space_id.clone(), self.path_epoch);
        let (target, path) = (path.to_owned(), path.to_owned());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_write_file(&space, &target, text, version).await },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                let Some(file) = this.canvas_editor.shared.files.get_mut(&path) else {
                    return;
                };
                file.saving = false;
                this.canvas_editor.epoch += 1;
                match result {
                    Ok(reply) => {
                        let version = reply.get("modifiedAt").and_then(|at| at.as_str());
                        file.version = version.map(str::to_owned);
                        let more = file.text != written;
                        this.show_shared(&path, cx);
                        if more {
                            this.save_shared(&path, cx);
                        }
                    }
                    Err(error) => {
                        let name = file_name(&path);
                        this.canvas_editor.error = Some(if error.status_code == Some(409) {
                            format!("{name} changed meanwhile, so your change was left out.")
                        } else {
                            format!("{name} could not be saved: {}", error.message)
                        });
                        this.stay();
                        this.read_shared_file(path, cx);
                    }
                }
                this.leave_if_saved(cx);
            },
        );
    }

    /// Writes what the user changed in a component into the script that draws it, for every
    /// frame. `late` when the frame loaded again after the user began.
    pub(super) fn apply_part_edit(
        &mut self,
        edit: &Edit,
        late: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let node = edit.nodes().next().unwrap_or_default();
        let shared = &self.canvas_editor.shared;
        let (path, _) = shared.script_of(node).ok_or("This frame is gone.")?;
        let path = path.to_owned();
        let base = node / parts::APART * parts::APART;
        if edit
            .nodes()
            .any(|node| node / parts::APART * parts::APART != base)
        {
            return Err("This would move the element out of its component.".into());
        }
        let shifted = shared.files[&path].shifted;
        if shifted || late && !edit.is_only_words() {
            return Err("This frame changed meanwhile. Try again.".into());
        }
        let own = edit.renamed(|node| node - base);
        let mut moved = None;
        let step = self.change_shared(
            &path,
            &node.to_string(),
            |script| {
                let (script, to) = parts::apply(script, &own)?;
                moved = to;
                Ok(script)
            },
            cx,
        )?;
        self.canvas_editor
            .history
            .record(step.into_iter().collect());
        if moved.is_some() {
            // It has another name now, which the board learns when the frame loads.
            self.live.let_go();
        }
        Ok(())
    }

    // ---- What there is to choose from ----

    /// The stylesheets of the frame at `path`; what a later one says goes over an earlier one.
    pub(super) fn sheets_of(&self, frame: &CanvasFrame) -> Vec<(&str, &Sheet)> {
        let mut found = Vec::new();
        for link in self.linked(frame) {
            if is_sheet(&link) {
                self.canvas_editor.shared.sheets(&link, &mut found);
            }
        }
        found
    }

    /// The stylesheets of all shown frames that name something.
    pub(super) fn shown_sheets(&self) -> Vec<(&str, &Sheet)> {
        let mut found: Vec<(&str, &Sheet)> = Vec::new();
        for placed in self.canvas.placed() {
            for (path, sheet) in self.sheets_of(&placed.frame) {
                let says = !sheet.tokens.is_empty() || !sheet.classes.is_empty();
                if says && !found.iter().any(|(one, _)| *one == path) {
                    found.push((path, sheet));
                }
            }
        }
        found
    }

    /// The named values a frame can use.
    pub(super) fn tokens_of(&self, frame: &CanvasFrame) -> Vec<Token> {
        let mut tokens: Vec<Token> = Vec::new();
        for token in self.sheets_of(frame).iter().flat_map(|(_, s)| &s.tokens) {
            match tokens.iter_mut().find(|one| one.name == token.name) {
                Some(one) => one.value.clone_from(&token.value),
                None => tokens.push(token.clone()),
            }
        }
        tokens
    }

    /// Changes a class in the stylesheet the frame has it from, for everything that wears it, and
    /// takes out what the picked element says of its own instead.
    pub(super) fn change_class(
        &mut self,
        frame: &str,
        node: usize,
        class: &str,
        changes: &[(String, Option<String>)],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let place = self.canvas_frame(frame).ok_or("This frame is gone.")?;
        let kind = place.kind;
        let sheets = self.sheets_of(place);
        let sheet = sheets.iter().rev().find(|(_, s)| s.class(class).is_some());
        let sheet = sheet.ok_or_else(|| format!(".{class} is no longer in a stylesheet."))?;
        let sheet = sheet.0.to_owned();
        let names: Vec<_> = changes.iter().map(|(name, _)| name.clone()).collect();
        let part = format!(".{class} {}", names.join(" "));
        let change = |css: &str| crate::models::canvas::shared::set_class(css, class, changes);
        let mut steps: Vec<_> = self
            .change_shared(&sheet, &part, change, cx)?
            .into_iter()
            .collect();
        if let Some((script, own)) = self.canvas_editor.shared.script_of(node) {
            let script = script.to_owned();
            let change = |js: &str| {
                parts::edit(js, own, |text, node| {
                    let without = markup::without_style(text, FrameKind::Html, node, &names);
                    Ok(without.unwrap_or_else(|| text.to_owned()))
                })
            };
            steps.extend(self.change_shared(&script, &part, change, cx)?);
        } else {
            let source = self.canvas_source(frame)?.to_owned();
            if let Some(next) = markup::without_style(&source, kind, node, &names) {
                let layer = self.canvas.selected_layer.clone();
                let next = super::Snapshot {
                    source: next,
                    layer: layer.clone(),
                };
                self.change_canvas(frame, next, false, cx)?;
                steps.push(Step::Text {
                    path: frame.to_owned(),
                    source,
                    layer,
                });
            }
        }
        if !steps.is_empty() {
            self.canvas_editor.history.record(steps);
        }
        Ok(())
    }
}
