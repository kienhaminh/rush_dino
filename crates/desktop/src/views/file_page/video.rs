//! Editable Space video documents. Commands operate on the same frame timeline as the
//! Space tool. The player and encoder only ever see immutable snapshots.
mod changes;
mod early;
mod jobs;
mod retouch;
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

use super::buffer::{FileBuffer, ReadOutcome, SaveOutcome};
use super::{FilePage, Picked, playback, spawn_api};
use crate::models::spaces::{FileKind, TreeEntry, file_name};

#[derive(Default)]
pub(super) struct VideoState {
    project: Option<Project>,
    pub(super) buffer: FileBuffer,
    undo: Vec<Project>,
    redo: Vec<Project>,
    error: Option<String>,
    library: Option<Vec<TreeEntry>>,
    media: jobs::MediaCache,
    refreshing: bool,
    importing: bool,
    show_text: bool,
    clip_tab: bool,
    theater: bool,
    zoom: u8,
    scroll: gpui::ScrollHandle,
    retouch: retouch::Panel,
    panels: Option<ui::Panels>,
    input: Option<Entity<InputState>>,
    editing_cue: Option<String>,
    position: u64,
    /// The continuous pointer position along the timeline while dragging.
    dragging: Option<f32>,
    /// The user went to this place themselves, so it goes with a message to the team.
    pub(super) picked: bool,
    player: playback::Player,
    #[cfg(target_os = "macos")]
    surface: Option<gpui::NativeView>,
    early: early::Early,
    ticking: bool,
    preview_requested: bool,
    proxy: Option<tempfile::TempDir>,
    opening_sources: Option<Arc<()>>,
    job: Option<Job>,
    frame_request: Option<jobs::FrameRequest>,
    frame_at: Option<u64>,
    exported: Option<PathBuf>,
}

const AUTO_PREVIEW_FRAMES: u64 = 60 * 30;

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
        let state = Self {
            input,
            panels: (kind == FileKind::Video).then(|| ui::Panels::new(cx)),
            retouch: match kind {
                FileKind::Video => retouch::Panel::new(cx),
                _ => Default::default(),
            },
            ..Self::default()
        };
        #[cfg(target_os = "macos")]
        let state = {
            let mut state = state;
            if kind == FileKind::Video {
                state.surface = state.player.attach(window, cx);
            }
            state
        };
        state
    }

    fn selected(&self) -> Option<usize> {
        self.project
            .as_ref()?
            .clip_at(self.position)
            .map(|(index, _)| index)
    }

    fn has_timeline(&self) -> bool {
        self.proxy.is_some() || self.player.direct()
    }

    fn has_current_preview(&self) -> bool {
        self.has_timeline()
            || (self.frame_at == Some(self.position) && self.player.holds() && self.job.is_none())
    }

    pub(super) fn selection(&self) -> Option<Picked> {
        if !self.picked {
            return None;
        }
        let project = self.project.as_ref()?;
        let (index, start) = project.clip_at(self.position)?;
        let clip = &project.clips[index];
        let source = changes::source_us(clip, self.position - start);
        Some(Picked {
            label: format!("Clip {}, {}", index + 1, time(self.position)),
            place: Some(format!(
                "timeline frame {} at 30 fps, clip frames {}–{}, source {:.6} s, {}×",
                self.position,
                start,
                start + clip.frames - 1,
                source as f64 / 1e6,
                clip.speed,
            )),
        })
    }

    pub(super) fn is_saving(&self) -> bool {
        self.buffer.saving
    }

    pub(super) fn pause(&mut self) {
        self.opening_sources = None;
        // A hidden page keeps its last picture but releases the warm decoder and audio device.
        self.dragging = None;
        self.pause_playback();
        self.leave_window();
        self.player.stop();
    }

    /// The page is closing: its pictures go from the graphics memory.
    pub(super) fn close(&mut self, cx: &mut gpui::App) {
        self.opening_sources = None;
        self.early = early::Early::default();
        self.frame_request = None;
        self.retouch.settle();
        self.dragging = None;
        self.player.clear();
        self.player.hold(None);
        self.player.free(cx);
    }

    /// The light of the frame on screen.
    pub(super) fn light(&self) -> Option<Arc<gpui::RenderImage>> {
        self.player.light()
    }

    pub(super) fn has_project(&self) -> bool {
        self.project.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        self.buffer.has_unsaved_edits()
    }

    pub(super) fn has_conflict(&self) -> bool {
        self.buffer.has_conflict()
    }

    pub(super) fn reset_for_retarget(&mut self) {
        self.pause();
        self.frame_request = None;
        self.buffer.reset_for_retarget(false);
        self.importing = false;
        self.refreshing = false;
        if let Some(job) = self.job.take() {
            job.cancel.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    fn exporting(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.preview)
    }

    fn invalidate(&mut self) {
        self.opening_sources = None;
        self.early = early::Early::default();
        self.frame_request = None;
        self.frame_at = None;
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
        self.dragging = None;
        self.player.clear();
        self.player.hold(None);
        self.retouch.settle();
        self.proxy = None;
        self.exported = None;
        self.error = None;
        self.editing_cue = None;
        self.buffer.generation = self.buffer.generation.wrapping_add(1);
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
            self.video.buffer.save_error = Some("The source file is unavailable.".into());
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
        self.video.position = project.frames() / 3;
        self.video.player.load(
            preview,
            project.frames(),
            &project.aspect,
            self.video.position,
        );
        self.video.proxy = tempfile::tempdir().ok();
        self.video.project = Some(project);
        self.tick_video(cx);
    }

    pub(super) fn load_video(&mut self, cx: &mut Context<Self>) {
        if self.video.library.is_none() {
            self.refresh_video_library(cx);
        }
        self.read_video(false, cx);
    }

    pub(super) fn export_video_draft(&mut self, cx: &mut Context<Self>) {
        self.export_video(jobs::Output::Draft, cx);
    }

    fn read_video(&mut self, reload: bool, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            self.video.buffer.take_pending_reload();
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let Some((read_seq, revision)) = self.video.buffer.begin_read(reload) else {
            return;
        };
        let force_reload = self.video.buffer.reload_pending;
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        let previous = self.video.buffer.modified_at.clone();
        let media = self
            .video
            .has_current_preview()
            .then(|| self.video.media.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move {
                let result = api.space_read_file(&id, &path).await;
                // Most polls hit the same revision. Only recheck the files backing
                // a ready preview when the project actually changed on disk.
                let reusable = if let Some(media) = media.filter(|_| {
                    result
                        .as_ref()
                        .is_ok_and(|r| r.file.modified_at != previous)
                }) {
                    tokio::task::spawn_blocking(move || media.is_current(&api, &id))
                        .await
                        .unwrap_or(false)
                } else {
                    false
                };
                (result, reusable)
            },
            move |this, (result, reusable), cx| {
                if this.path_epoch != path_epoch || !this.video.buffer.is_current_read(read_seq) {
                    return;
                }
                let state = &mut this.video;
                if this.detached_reason.is_some() {
                    state.buffer.reading = false;
                    state.buffer.take_pending_reload();
                    return;
                }
                let effective_reload = force_reload || state.buffer.reload_pending;
                if !effective_reload && state.buffer.generation != revision {
                    state.buffer.reading = false;
                    return;
                }
                let file = match result {
                    Ok(content) => content.file,
                    Err(err) => {
                        state.buffer.finish_read_err(err.message, true);
                        return;
                    }
                };
                if !effective_reload
                    && file.modified_at.is_some()
                    && state.buffer.modified_at == file.modified_at
                {
                    state.buffer.reading = false;
                    state.buffer.take_pending_reload();
                    state.buffer.save_error = None;
                    return;
                }
                if file.binary || file.truncated || file.modified_at.is_none() {
                    state.buffer.finish_read_err(
                        "This project is incomplete or too large to edit.".into(),
                        true,
                    );
                    return;
                }
                match Project::parse(file.content.as_deref().unwrap_or("")) {
                    Ok(project) => {
                        if state
                            .buffer
                            .finish_read_ok(revision, file.modified_at, effective_reload)
                            == ReadOutcome::Applied
                        {
                            if let Some(old) = &state.project {
                                if reusable
                                    && !effective_reload
                                    && state.has_current_preview()
                                    && changes::same_movie(old, &project)
                                {
                                    // Saving source transcripts should not interrupt playback.
                                    // Old undo entries must never overwrite new notes.
                                    if old != &project {
                                        state.undo.clear();
                                        state.redo.clear();
                                        state.buffer.generation =
                                            state.buffer.generation.wrapping_add(1);
                                        state.project = Some(project);
                                    }
                                    return;
                                }
                                if state.picked {
                                    match changes::follow(old, &project, state.position) {
                                        Some(at) => state.position = at,
                                        None => state.picked = false,
                                    }
                                }
                                this.cursors.note_changes(
                                    &this.path,
                                    changes::changes(old, &project),
                                    std::time::Instant::now(),
                                );
                            }
                            let preview = (1..=AUTO_PREVIEW_FRAMES).contains(&project.frames());
                            state.project = Some(project);
                            state.invalidate();
                            state.undo.clear();
                            state.redo.clear();
                            this.sync_selection(cx);
                            if !this.open_sources(cx) {
                                if preview {
                                    this.render_movie(None, cx);
                                } else {
                                    this.request_video_frame(cx);
                                }
                            }
                        }
                    }
                    Err(e) => state
                        .buffer
                        .finish_read_err(format!("Could not load video project. {e}"), true),
                }
            },
        );
    }

    pub(super) fn save_video(&mut self, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let Some(p) = &self.video.project else {
            return;
        };
        if self.video.buffer.modified_at.is_none() {
            return;
        }
        let content = match serde_json::to_string(p) {
            Ok(text) => text,
            Err(e) => {
                self.video.buffer.save_error = Some(e.to_string());
                self.stay();
                return;
            }
        };
        let Some((revision, Some(expected))) = self.video.buffer.begin_save(false) else {
            return;
        };
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_write_file(&id, &path, content, Some(expected))
                    .await
            },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                if this.detached_reason.is_some() {
                    this.video.buffer.saving = false;
                    this.stay();
                    return;
                }
                if this.video.buffer.reload_pending {
                    this.video.buffer.saving = false;
                    this.stay();
                    this.read_video(true, cx);
                    return;
                }
                match result {
                    Ok(answer) => {
                        let next_modified_at = answer
                            .get("modifiedAt")
                            .and_then(|s| s.as_str())
                            .map(str::to_owned);
                        match this
                            .video
                            .buffer
                            .finish_save_ok(revision, next_modified_at, false)
                        {
                            SaveOutcome::MissingRevision => {
                                this.video.buffer.save_error = Some(
                                    "Could not confirm the new revision. Save a draft copy before reloading."
                                        .into(),
                                );
                                this.stay();
                            }
                            SaveOutcome::RetrySave => {
                                this.save_video(cx);
                            }
                            SaveOutcome::ReloadPending => {
                                this.stay();
                                this.read_video(true, cx);
                            }
                            SaveOutcome::Clean => {
                                this.leave_if_saved(cx);
                            }
                        }
                    }
                    Err(e) => {
                        this.stay();
                        if e.status_code == Some(409) {
                            this.video.buffer.finish_save_conflict(
                                "Project changed in the Space. Save a draft before reloading."
                                    .into(),
                            );
                        } else {
                            this.video.buffer.finish_save_err(e.message);
                        }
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
        let direct = self.open_sources(cx);
        // Only refresh a short, already requested preview. Wait through bursts
        // of trim clicks and never interrupt a movie export.
        if !direct
            && self.video.preview_requested
            && self
                .video
                .project
                .as_ref()
                .is_some_and(|p| (1..=AUTO_PREVIEW_FRAMES).contains(&p.frames()))
        {
            let revision = self.video.buffer.generation;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let v = &this.video;
                    if v.buffer.generation == revision
                        && v.job.is_none()
                        && v.proxy.is_none()
                        && v.exported.is_none()
                    {
                        this.render_movie(None, cx);
                    }
                });
            })
            .detach();
        }
        if !direct
            && self
                .video
                .project
                .as_ref()
                .is_some_and(|p| p.frames() > AUTO_PREVIEW_FRAMES)
        {
            self.request_video_frame(cx);
        }
        self.video.buffer.dirty = true;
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
        self.video.dragging = None;
        self.video.picked = true;
        self.video.position = position.min(p.frames().saturating_sub(1));
        self.video.leave_window();
        self.video.retouch.settle();
        if self.video.has_timeline() {
            self.video.player.seek(self.video.position);
            self.tick_video(cx);
        } else if self.video.opening_sources.is_none() {
            self.request_video_frame(cx);
        }
        self.sync_selection(cx);
        cx.notify();
    }

    fn play_video(&mut self, cx: &mut Context<Self>) {
        playback::trace(
            if self.video.playing() {
                "pause_input"
            } else {
                "input"
            },
            self.video.position,
            self.video.player.direct(),
        );
        if self.video.dragging.take().is_some() {
            self.seek_video(self.video.position, cx);
        }
        if self.video.playing() {
            self.video.pause_playback();
            self.tick_video(cx);
            self.sync_selection(cx);
            cx.notify();
        } else if self.video.opening_sources.is_some() {
            self.video.early.playing = true;
            cx.notify();
        } else if self.video.has_timeline() {
            self.video.player.toggle();
            self.video.position = self.video.player.position();
            self.video.player.free(cx);
            self.tick_video(cx);
            cx.notify();
        } else if self
            .video
            .project
            .as_ref()
            .is_some_and(|p| p.frames() > AUTO_PREVIEW_FRAMES)
        {
            self.play_early(cx);
        } else if self.video.job.is_none() {
            self.video.early.playing = true;
            self.render_movie(None, cx);
        }
    }

    fn tick_video(&mut self, cx: &mut Context<Self>) {
        if self.video.ticking || !self.video.player.needs_tick() {
            return;
        }
        self.video.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                let Ok((true, wait, Some(ready))) = this.update(cx, |this, cx| {
                    let v = &mut this.video;
                    let opening = v.player.waiting_for_source();
                    let before = (v.position, v.player.picture_id());
                    let clip = v.selected();
                    #[cfg(target_os = "macos")]
                    v.schedule_next_window();
                    let playing = v.playing();
                    let wait = v.player.tick();
                    if v.player.direct() && v.player.error().is_some() {
                        // A failed source, image layer or audio track must go
                        // through the compositor with all edits preserved.
                        v.ticking = false;
                        this.fallback_preview(playing, cx);
                        return (false, None, None);
                    }
                    #[cfg(target_os = "macos")]
                    if cx.is_test() {
                        v.player.capture_frame();
                    }
                    v.player.free(cx);
                    if let Some(at) = v.player_frame() {
                        v.position = at;
                    }
                    v.ticking = v.player.needs_tick();
                    let ticking = v.ticking;
                    let opened = opening && !v.player.waiting_for_source();
                    let ready = v.player.frame_ready();
                    // A wakeup may be early, or a decoder notification may still
                    // be pending from the last picture. Don't redraw a static page.
                    let changed = before != (v.position, v.player.picture_id());
                    if !ticking && v.dragging.is_none() {
                        if v.playing_window() {
                            this.advance_window(cx);
                        }
                        if !this.video.playing() {
                            this.sync_selection(cx);
                            this.show_retouch(cx);
                        }
                    }
                    if !ticking || opened {
                        cx.notify();
                    } else if changed {
                        let v = &this.video;
                        if v.playing()
                            && !v.show_text
                            && v.selected() == clip
                            && let Some(panels) = &v.panels
                        {
                            panels.frame_changed(cx);
                        } else {
                            cx.notify();
                        }
                    }
                    (ticking, wait, ready)
                }) else {
                    break;
                };
                match wait {
                    Some(delay) => cx.background_executor().timer(delay).await,
                    None => ready.notified().await,
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn a_pick_reports_both_clocks_once_to_the_team() {
        let mut project = Project::new("Talk");
        project
            .apply(Edit::Append {
                path: "clip.mp4".into(),
                duration_us: 4_000_000,
            })
            .unwrap();
        project.apply(Edit::Split { at: 60 }).unwrap();
        project
            .apply(Edit::Speed {
                index: 1,
                speed: 2.0,
            })
            .unwrap();
        let mut state = VideoState {
            project: Some(project),
            position: 75,
            ..Default::default()
        };
        assert!(state.selection().is_none());
        state.picked = true;
        let picked = state.selection().unwrap();
        assert_eq!(picked.label, "Clip 2, 00:02.500");
        let message = crate::views::composer::selected_text("Cắt ở đây", Some(&picked));
        assert_eq!(
            message,
            "Cắt ở đây\n\nSelected in the file: Clip 2, 00:02.500 (timeline frame 75 at 30 fps, clip frames 60–89, source 3.000000 s, 2×)"
        );
    }
}
