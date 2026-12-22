//! Editable Space video documents. Commands operate on the same frame timeline as the
//! Space tool. The player and encoder only ever see immutable snapshots.
mod changes;
mod jobs;
mod ui;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{AppContext as _, Context, Entity, Keystroke, Window};
use gpui_component::input::InputState;
use rushdino_video::{Edit, Project};

use super::{FilePage, playback, spawn_api};
use crate::models::spaces::{FileKind, TreeEntry, file_name};

#[derive(Default)]
pub(super) struct VideoState {
    project: Option<Project>,
    modified_at: Option<String>,
    reading: bool,
    saving: bool,
    pub(super) dirty: bool,
    pub(super) conflict: bool,
    revision: u64,
    undo: Vec<Project>,
    redo: Vec<Project>,
    error: Option<String>,
    save_error: Option<String>,
    library: Option<Vec<TreeEntry>>,
    media: jobs::MediaCache,
    refreshing: bool,
    importing: bool,
    show_text: bool,
    clip_tab: bool,
    theater: bool,
    zoom: u8,
    scroll: gpui::ScrollHandle,
    input: Option<Entity<InputState>>,
    editing_cue: Option<String>,
    position: u64,
    /// The user went to this place themselves, so it goes with a message to the team.
    pub(super) picked: bool,
    player: playback::Player,
    ticking: bool,
    preview_requested: bool,
    proxy: Option<tempfile::TempDir>,
    job: Option<Job>,
    exported: Option<PathBuf>,
}

struct Job {
    cancel: Arc<AtomicBool>,
    preview: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn time(frame: u64) -> String {
    format!(
        "{:02}:{:02}.{:03}",
        frame / 1800,
        frame / 30 % 60,
        (frame % 30 * 1000 + 15) / 30
    )
}

impl VideoState {
    pub(super) fn new(kind: FileKind, window: &mut Window, cx: &mut Context<FilePage>) -> Self {
        let input = (kind == FileKind::Video)
            .then(|| cx.new(|cx| InputState::new(window, cx).placeholder("Caption or title…")));
        Self {
            input,
            ..Self::default()
        }
    }

    fn selected(&self) -> Option<usize> {
        let mut end = 0;
        self.project.as_ref()?.clips.iter().position(|c| {
            end += c.frames;
            self.position < end
        })
    }

    pub(super) fn selection_label(&self) -> Option<String> {
        let index = self.selected().filter(|_| self.picked)?;
        let project = self.project.as_ref()?;
        let clip = &project.clips[index];
        Some(format!(
            "Clip {}, frame {}, {:.2}×",
            index + 1,
            self.position,
            clip.speed
        ))
    }

    pub(super) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(super) fn pause(&mut self) {
        self.player.pause();
    }

    /// The page is closing: its pictures go from the graphics memory.
    pub(super) fn close(&mut self, cx: &mut gpui::App) {
        self.player.clear();
        self.player.free(cx);
    }

    /// The light of the frame on screen.
    pub(super) fn light(&self) -> Option<Arc<gpui::RenderImage>> {
        self.player.light()
    }

    fn exporting(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.preview)
    }

    fn invalidate(&mut self) {
        if !self.exporting() {
            self.job = None;
        }
        if let Some(p) = &self.project {
            if p.clips.is_empty() {
                self.theater = false;
                self.zoom = 0;
            }
            self.media.retain_project(p);
        }
        self.player.clear();
        self.proxy = None;
        self.exported = None;
        self.error = None;
        self.editing_cue = None;
        self.revision += 1;
        self.position = self.position.min(
            self.project
                .as_ref()
                .map_or(0, |p| p.frames().saturating_sub(1)),
        );
    }
}

impl FilePage {
    #[cfg(feature = "visual-snapshot")]
    pub(super) fn preview_video(&mut self, failed: bool) {
        if failed {
            self.video.save_error = Some("The source file is unavailable.".into());
        } else {
            self.video.project = Some(Project::new("Launch film"));
        }
    }

    /// A project cut from files on this computer, with its preview already rendered.
    #[cfg(feature = "visual-snapshot")]
    pub(super) fn preview_edit(
        &mut self,
        project: Project,
        sources: Vec<(String, PathBuf)>,
        preview: PathBuf,
        cx: &mut Context<Self>,
    ) {
        for (path, file) in sources {
            if let Some(clip) = project.clips.iter().find(|clip| clip.path == path) {
                self.video
                    .media
                    .insert_fixture(&path, file, clip.source_duration_us);
            }
        }
        self.video.library = self
            .app_state
            .read(cx)
            .spaces
            .trees
            .get(&self.space_id)
            .and_then(|tree| match tree {
                crate::models::spaces::Load::Ready(tree) => Some(
                    tree.entries
                        .iter()
                        .filter(|e| !e.is_folder())
                        .cloned()
                        .collect(),
                ),
                _ => None,
            });
        self.video
            .player
            .load(preview, project.frames(), &project.aspect);
        self.video.proxy = tempfile::tempdir().ok();
        self.video.position = project.frames() / 3;
        self.video.project = Some(project);
        self.video.player.seek(self.video.position);
        self.tick_video(cx);
    }

    pub(super) fn load_video(&mut self, cx: &mut Context<Self>) {
        if self.video.library.is_none() {
            self.refresh_video_library(cx);
        }
        self.read_video(false, cx);
    }

    fn read_video(&mut self, reload: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let state = &mut self.video;
        if state.reading || state.saving || (!reload && state.dirty) {
            return;
        }
        state.reading = true;
        let revision = state.revision;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&id, &path).await },
            move |this, result, cx| {
                let state = &mut this.video;
                state.reading = false;
                if state.revision != revision {
                    return;
                }
                let file = match result {
                    Ok(content) => content.file,
                    Err(err) => {
                        state.save_error = Some(err.message);
                        return;
                    }
                };
                if !reload && file.modified_at.is_some() && state.modified_at == file.modified_at {
                    state.save_error = None;
                    return;
                }
                if file.binary || file.truncated || file.modified_at.is_none() {
                    state.save_error =
                        Some("This project is incomplete or too large to edit.".into());
                    return;
                }
                match Project::parse(file.content.as_deref().unwrap_or("")) {
                    Ok(project) => {
                        if let Some(old) = &state.project {
                            this.cursors.note_changes(
                                &this.path,
                                changes::changes(old, &project),
                                std::time::Instant::now(),
                            );
                        }
                        let preview = (1..=1800).contains(&project.frames());
                        state.project = Some(project);
                        state.modified_at = file.modified_at;
                        state.invalidate();
                        state.undo.clear();
                        state.redo.clear();
                        state.save_error = None;
                        state.dirty = false;
                        state.conflict = false;
                        this.sync_selection(cx);
                        if preview {
                            this.render_movie(None, false, cx);
                        }
                    }
                    Err(e) => state.save_error = Some(format!("Could not load video project. {e}")),
                }
            },
        );
    }

    pub(super) fn save_video(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let state = &mut self.video;
        if !state.dirty || state.saving || state.conflict {
            return;
        }
        let (Some(p), Some(expected)) = (&state.project, state.modified_at.clone()) else {
            return;
        };
        let content = match serde_json::to_string(p) {
            Ok(text) => text,
            Err(e) => {
                state.save_error = Some(e.to_string());
                self.stay();
                return;
            }
        };
        let revision = state.revision;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        state.saving = true;
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_write_file(&id, &path, content, Some(expected))
                    .await
            },
            move |this, result, cx| {
                let state = &mut this.video;
                state.saving = false;
                match result {
                    Ok(answer) => {
                        state.modified_at = answer
                            .get("modifiedAt")
                            .and_then(|s| s.as_str())
                            .map(str::to_owned);
                        if state.modified_at.is_none() {
                            state.conflict = true;
                            state.save_error = Some("Could not confirm the new revision. Save a draft copy before reloading.".into());
                            this.stay();
                        } else if revision != state.revision {
                            this.save_video(cx);
                        } else {
                            state.dirty = false;
                            state.save_error = None;
                            this.leave_if_saved(cx);
                        }
                    }
                    Err(e) => {
                        state.conflict = e.status_code == Some(409);
                        state.save_error = Some(if state.conflict {
                            "Project changed in the Space. Save a draft before reloading.".into()
                        } else {
                            e.message
                        });
                        this.stay();
                    }
                }
            },
        );
    }

    fn edit_video(&mut self, op: Edit, cx: &mut Context<Self>) {
        let Some(mut next) = self.video.project.clone() else {
            return;
        };
        let select = match op {
            Edit::Append { .. } => Some(next.clips.len()),
            Edit::Move { to, .. } => Some(to),
            Edit::Speed { index, .. } | Edit::Trim { index, .. } => Some(index),
            _ => None,
        };
        if let Err(e) = next.apply(op) {
            self.video.error = Some(e);
            cx.notify();
            return;
        }
        if let Some(index) = select {
            self.video.position = next.clip_start(index).unwrap_or_default();
        }
        self.replace_video(next, cx);
    }

    fn replace_video(&mut self, next: Project, cx: &mut Context<Self>) {
        if self.video.project.as_ref() == Some(&next) {
            return;
        }
        if let Some(old) = self.video.project.replace(next) {
            if self.video.undo.len() >= 48 {
                self.video.undo.remove(0);
            }
            self.video.undo.push(old);
        }
        self.video.redo.clear();
        self.video_changed(cx);
    }

    fn video_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let (from, to) = if redo {
            (&mut v.redo, &mut v.undo)
        } else {
            (&mut v.undo, &mut v.redo)
        };
        let Some(next) = from.pop() else { return };
        if let Some(old) = v.project.replace(next) {
            to.push(old);
        }
        self.video_changed(cx);
    }

    fn video_changed(&mut self, cx: &mut Context<Self>) {
        self.video.invalidate();
        // Only refresh a short, already requested preview. Wait through bursts
        // of trim clicks and never interrupt a movie export.
        if self.video.preview_requested
            && self
                .video
                .project
                .as_ref()
                .is_some_and(|p| (1..=1800).contains(&p.frames()))
        {
            let revision = self.video.revision;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let v = &this.video;
                    if v.revision == revision
                        && v.job.is_none()
                        && v.proxy.is_none()
                        && v.exported.is_none()
                    {
                        this.render_movie(None, false, cx);
                    }
                });
            })
            .detach();
        }
        self.video.dirty = true;
        self.sync_selection(cx);
        self.save_video(cx);
        cx.notify();
    }

    pub(super) fn video_key(&mut self, keys: &Keystroke, cx: &mut Context<Self>) {
        let at = self.video.position;
        match (
            keys.modifiers.platform || keys.modifiers.control,
            keys.key.as_str(),
        ) {
            (true, "z") => self.video_history(keys.modifiers.shift, cx),
            (true, "b") => self.edit_video(Edit::Split { at }, cx),
            (false, "space") => self.play_video(cx),
            (false, "left") => self.seek_video(at.saturating_sub(1), cx),
            (false, "right") => self.seek_video(at.saturating_add(1), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn seek_video(&mut self, position: u64, cx: &mut Context<Self>) {
        let Some(p) = &self.video.project else { return };
        self.video.picked = true;
        self.video.position = position.min(p.frames().saturating_sub(1));
        self.video.player.seek(self.video.position);
        self.tick_video(cx);
        self.sync_selection(cx);
        cx.notify();
    }

    fn play_video(&mut self, cx: &mut Context<Self>) {
        if self.video.proxy.is_some() {
            self.video.player.toggle();
            self.tick_video(cx);
        } else if self.video.job.is_none() {
            self.render_movie(None, true, cx);
        }
    }

    fn tick_video(&mut self, cx: &mut Context<Self>) {
        if self.video.ticking || !self.video.player.needs_tick() {
            return;
        }
        self.video.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
                let Ok(true) = this.update(cx, |this, cx| {
                    let v = &mut this.video;
                    v.player.tick();
                    v.player.free(cx);
                    if v.proxy.is_some() {
                        v.position = v.player.position();
                    }
                    v.ticking = v.player.needs_tick();
                    let ticking = v.ticking;
                    if !ticking {
                        this.sync_selection(cx);
                    }
                    cx.notify();
                    ticking
                }) else {
                    break;
                };
            }
        })
        .detach();
    }
}
