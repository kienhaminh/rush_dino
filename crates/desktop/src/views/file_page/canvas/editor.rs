//! The local canvas draft and its revision-checked Space writes.
use std::collections::{HashMap, VecDeque};

use super::super::buffer::{FileBuffer, SaveOutcome};
use super::{FilePage, Panel, spawn_api};
use crate::models::canvas::edit::{self, Property, ShapeKind};
use crate::models::canvas::{
    CanvasFrame, FrameContent, FrameImage, FrameKind, frame_key, parse_frame,
};
use crate::models::spaces::{NewFileKind, file_name};
use crate::theme::{RushTheme, ghost_button};
use crate::views::file_page::header::notice_line;
use gpui::{AnyElement, Context, IntoElement as _};

#[derive(Default)]
pub(in super::super) struct CanvasEditorState {
    pub(in super::super) panel: Panel,
    pub(in super::super) open: Option<bool>,
    pub(in super::super) narrow: bool,
    pub(super) reading: bool,
    pub(super) epoch: u64,
    /// Keyed by the listing entry. Conditional writes use the token from the content read.
    pub(in super::super) versions: HashMap<String, String>,
    pub(super) pending_selection: Option<(String, String)>,
    pending: HashMap<String, Draft>,
    history: History,
    creating: bool,
    pub(super) error: Option<String>,
    #[cfg(feature = "visual-snapshot")]
    pub(in super::super) fixture: bool,
}

#[derive(Default)]
struct Draft {
    buffer: FileBuffer,
}

#[derive(Clone)]
pub(super) struct Snapshot {
    pub(super) source: String,
    pub(super) layer: Option<String>,
}

#[derive(Default)]
struct History {
    path: String,
    before: VecDeque<Snapshot>,
    after: Vec<Snapshot>,
}

impl History {
    fn record(&mut self, path: &str, previous: Snapshot) {
        if self.path != path {
            *self = Self {
                path: path.into(),
                ..Self::default()
            };
        }
        self.after.clear();
        self.before.push_back(previous);
        while self.before.len() > 32
            || self.before.iter().map(|s| s.source.len()).sum::<usize>() > 8 * 1024 * 1024
        {
            self.before.pop_front();
        }
    }

    fn step(&mut self, redo: bool, current: Snapshot) -> Option<Snapshot> {
        if redo {
            let next = self.after.pop()?;
            self.before.push_back(current);
            Some(next)
        } else {
            let prev = self.before.pop_back()?;
            self.after.push(current);
            Some(prev)
        }
    }
}

impl CanvasEditorState {
    pub(in super::super) fn dirty(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(in super::super) fn is_saving(&self) -> bool {
        self.pending.values().any(|p| p.buffer.saving)
    }
    pub(in super::super) fn conflict(&self) -> bool {
        self.pending.values().any(|p| p.buffer.has_conflict())
    }
    pub(super) fn invalidate_history(&mut self, path: &str) {
        if self.history.path == path {
            self.history = History::default();
        }
    }
    pub(super) fn reset_for_retarget(&mut self) {
        let panel = self.panel;
        let open = self.open;
        let narrow = self.narrow;
        let epoch = self.epoch.wrapping_add(1);
        #[cfg(feature = "visual-snapshot")]
        let fixture = self.fixture;
        *self = Self {
            panel,
            open,
            narrow,
            epoch,
            #[cfg(feature = "visual-snapshot")]
            fixture,
            ..Self::default()
        };
    }
}

impl FilePage {
    fn canvas_frame(&self, path: &str) -> Option<&CanvasFrame> {
        self.canvas
            .detail
            .as_ref()?
            .pages
            .iter()
            .flat_map(|p| &p.frames)
            .find(|f| f.path == path)
    }

    pub(super) fn canvas_source(&self, path: &str) -> Result<&str, String> {
        let frame = self.canvas_frame(path).ok_or("Choose a frame first.")?;
        if frame.kind != FrameKind::Svg {
            return Err("This frame is edited through the team chat.".into());
        }
        match self.canvas.frames.get(&frame_key(frame)) {
            Some(FrameContent::Ready { content, .. }) => Ok(content),
            _ => Err("Wait for the frame to finish loading.".into()),
        }
    }

    /// Whether the panel beside the board shows. Until the user opens or closes it, it comes
    /// with a selection: without one it has nothing to say.
    pub(in super::super) fn canvas_panel_open(&self) -> bool {
        self.canvas_editor
            .open
            .unwrap_or(!self.canvas_editor.narrow && self.canvas.selected_frame.is_some())
    }

    pub(super) fn show_canvas_properties(&mut self, cx: &mut Context<Self>) {
        if !self.canvas_editor.narrow || self.canvas_editor.open == Some(true) {
            self.canvas_editor.panel = Panel::Properties;
            if self.canvas_editor.open == Some(false) {
                self.canvas_editor.open = Some(true);
            }
        }
        cx.notify();
    }

    pub(super) fn canvas_is_creating(&self) -> bool {
        self.canvas_editor.creating
    }

    pub(super) fn create_canvas_frame(&mut self, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() || self.canvas_editor.creating {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let folder = self
            .canvas
            .page()
            .map(|p| p.folder.clone())
            .unwrap_or_default();
        let parent = if folder.is_empty() {
            self.path.clone()
        } else {
            format!("{}/{}", self.path, folder)
        };
        let names: std::collections::HashSet<_> = self
            .canvas
            .page()
            .into_iter()
            .flat_map(|p| &p.frames)
            .map(|f| file_name(&f.path).to_lowercase())
            .collect();
        let name = (1..)
            .map(|n| format!("Frame {n}.svg"))
            .find(|name| !names.contains(&name.to_lowercase()))
            .unwrap();
        let path = format!("{parent}/{name}");
        self.canvas_editor.creating = true;
        let space = self.space_id.clone();
        let path_epoch = self.path_epoch;
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_new_file(&space, &parent, &name, NewFileKind::SvgFrame)
                    .await
            },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                this.canvas_editor.creating = false;
                match result {
                    Ok(_) => {
                        this.canvas_editor.epoch += 1;
                        this.canvas_editor.error = None;
                        this.canvas_editor.pending_selection = Some((folder, path));
                    }
                    Err(err) => this.canvas_editor.error = Some(err.message),
                }
                this.load_canvas(cx);
            },
        );
    }

    pub(super) fn apply_canvas_property(
        &mut self,
        prop: Property,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let path = self
            .canvas
            .selected_frame
            .clone()
            .ok_or("Choose a frame first.")?;
        let id = self
            .canvas
            .selected_layer
            .clone()
            .ok_or("Choose a layer first.")?;
        let new = edit::set_property(self.canvas_source(&path)?, &id, prop, value)
            .map_err(|e| e.to_string())?;
        self.change_canvas(
            &path,
            Snapshot {
                source: new,
                layer: Some(id),
            },
            true,
            cx,
        )
    }

    pub(super) fn add_canvas_shape(&mut self, kind: ShapeKind, cx: &mut Context<Self>) {
        let result = (|| {
            let path = self
                .canvas
                .selected_frame
                .clone()
                .ok_or("Choose an SVG frame first.")?;
            let frame = self
                .canvas_frame(&path)
                .ok_or("Choose an SVG frame first.")?;
            let parsed = self
                .canvas
                .parsed(frame)
                .ok_or("Wait for the frame to load.")?;
            let offset = (parsed.layers.len() % 7) as f64 * 12.0;
            let x = (parsed.size.width * 0.25 + offset).min(parsed.size.width * 0.85);
            let y = (parsed.size.height * 0.25 + offset).min(parsed.size.height * 0.85);
            let (source, id) = edit::add_shape(self.canvas_source(&path)?, kind, x, y)
                .map_err(|e| e.to_string())?;
            self.change_canvas(
                &path,
                Snapshot {
                    source,
                    layer: Some(id),
                },
                true,
                cx,
            )?;
            self.show_canvas_properties(cx);
            Ok(())
        })();
        self.canvas_editor.error = result.err();
        cx.notify();
    }

    pub(super) fn delete_canvas_layer(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(id)) = (
            self.canvas.selected_frame.clone(),
            self.canvas.selected_layer.clone(),
        ) else {
            return;
        };
        let result = self
            .canvas_source(&path)
            .and_then(|s| edit::delete_layer(s, &id).map_err(|e| e.to_string()))
            .and_then(|source| {
                self.change_canvas(
                    &path,
                    Snapshot {
                        source,
                        layer: None,
                    },
                    true,
                    cx,
                )
            });
        self.canvas_editor.error = result.err();
        cx.notify();
    }

    pub(super) fn move_canvas_layer(
        &mut self,
        path: &str,
        id: &str,
        dx: f64,
        dy: f64,
        cx: &mut Context<Self>,
    ) {
        if self.canvas.selected_frame.as_deref() != Some(path)
            || self.canvas.selected_layer.as_deref() != Some(id)
        {
            return;
        }
        let result = self
            .canvas_source(path)
            .and_then(|s| edit::move_layer(s, id, dx, dy).map_err(|e| e.to_string()))
            .and_then(|source| {
                self.change_canvas(
                    path,
                    Snapshot {
                        source,
                        layer: Some(id.into()),
                    },
                    true,
                    cx,
                )
            });
        self.canvas_editor.error = result.err();
        cx.notify();
    }

    pub(super) fn change_canvas(
        &mut self,
        path: &str,
        next: Snapshot,
        record: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let frame = self.canvas_frame(path).ok_or("Choose a frame first.")?;
        let key = frame_key(frame);
        if !self.canvas_editor.versions.contains_key(&key) {
            return Err("Reload this frame before editing.".into());
        }
        if next.source.len() as u64 > crate::models::canvas::MAX_FRAME_BYTES {
            return Err("This edit exceeds the 1 MiB editable frame size.".into());
        }
        let prev = self.canvas_source(path)?;
        if prev == next.source {
            return Ok(());
        }
        if record {
            let previous = Snapshot {
                source: prev.to_owned(),
                layer: self.canvas.selected_layer.clone(),
            };
            self.canvas_editor.history.record(path, previous);
        }
        let parsed = parse_frame(&next.source, FrameKind::Svg);
        self.canvas.frames.insert(
            key.clone(),
            FrameContent::Ready {
                content: next.source,
                parsed,
            },
        );
        if let Some(FrameImage::Ready(old)) = self.canvas.images.remove(&key) {
            self.canvas.stale_images.insert(path.into(), old);
        }
        self.canvas.selected_frame = Some(path.into());
        self.canvas.selected_layer = next.layer;
        self.canvas_editor.epoch += 1;
        self.canvas_editor.error = None;
        let draft = self.canvas_editor.pending.entry(path.into()).or_default();
        draft.buffer.mark_dirty();
        #[cfg(feature = "visual-snapshot")]
        if self.canvas_editor.fixture {
            self.canvas_editor.pending.remove(path);
        }
        self.flush_canvas_frame(path, cx);
        self.draw_next(cx);
        self.sync_selection(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn canvas_can_undo(&self, redo: bool) -> bool {
        let history = &self.canvas_editor.history;
        self.canvas.selected_frame.as_deref() == Some(&history.path)
            && if redo {
                !history.after.is_empty()
            } else {
                !history.before.is_empty()
            }
    }

    pub(in super::super) fn canvas_undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if !self.canvas_can_undo(redo) {
            return;
        }
        let path = self.canvas_editor.history.path.clone();
        let Ok(source) = self.canvas_source(&path).map(str::to_owned) else {
            return;
        };
        let current = Snapshot {
            source,
            layer: self.canvas.selected_layer.clone(),
        };
        if let Some(next) = self.canvas_editor.history.step(redo, current) {
            self.canvas_editor.error = self.change_canvas(&path, next, false, cx).err();
        }
    }

    pub(in super::super) fn save_canvas(&mut self, cx: &mut Context<Self>) {
        for path in self
            .canvas_editor
            .pending
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            self.flush_canvas_frame(&path, cx);
        }
    }

    fn flush_canvas_frame(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let Some(frame) = self.canvas_frame(path) else {
            return;
        };
        let key = frame_key(frame);
        let Some(version) = self.canvas_editor.versions.get(&key).cloned() else {
            return;
        };
        let Some(FrameContent::Ready { content, .. }) = self.canvas.frames.get(&key) else {
            return;
        };
        let Some(draft) = self.canvas_editor.pending.get_mut(path) else {
            return;
        };
        draft.buffer.modified_at = Some(version.clone());
        let Some((generation, _)) = draft.buffer.begin_save(false) else {
            return;
        };
        let content = content.clone();
        let bytes = content.len() as u64;
        let space = self.space_id.clone();
        let target = path.to_string();
        let path = target.clone();
        let path_epoch = self.path_epoch;
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_write_file(&space, &target, content, Some(version))
                    .await
            },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                let Some(draft) = this.canvas_editor.pending.get_mut(&path) else {
                    return;
                };
                match result {
                    Ok(reply) => {
                        let next_version = reply
                            .get("modifiedAt")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        let saved_version = next_version.clone();
                        match draft.buffer.finish_save_ok(generation, next_version, false) {
                            SaveOutcome::MissingRevision => {
                                draft.buffer.save_error =
                                    Some("Could not confirm the saved revision.".into());
                                this.stay();
                            }
                            SaveOutcome::Clean => {
                                if let Some(version) = saved_version {
                                    this.rekey_frame(&path, &version, bytes);
                                }
                                this.canvas_editor.epoch += 1;
                                this.canvas_editor.pending.remove(&path);
                                this.leave_if_saved(cx);
                            }
                            SaveOutcome::RetrySave | SaveOutcome::ReloadPending => {
                                if let Some(version) = saved_version {
                                    this.rekey_frame(&path, &version, bytes);
                                }
                                this.canvas_editor.epoch += 1;
                                this.flush_canvas_frame(&path, cx);
                                this.leave_if_saved(cx);
                            }
                        }
                    }
                    Err(err) => {
                        if err.status_code == Some(409) {
                            draft.buffer.finish_save_conflict(format!(
                                "{} changed on the server. Your draft is still open.",
                                file_name(&path)
                            ));
                        } else {
                            draft.buffer.finish_save_err(err.message);
                        }
                        this.stay();
                    }
                }
            },
        );
    }

    fn rekey_frame(&mut self, path: &str, version: &str, bytes: u64) {
        let Some(entry) = self
            .canvas
            .detail
            .as_mut()
            .into_iter()
            .flat_map(|d| &mut d.pages)
            .flat_map(|p| &mut p.frames)
            .find(|f| f.path == path)
        else {
            return;
        };
        let old = frame_key(entry);
        entry.modified_at = Some(version.into());
        entry.bytes = bytes;
        let new = frame_key(entry);
        self.canvas_editor.versions.remove(&old);
        self.canvas_editor
            .versions
            .insert(new.clone(), version.into());
        if let Some(content) = self.canvas.frames.remove(&old) {
            self.canvas.frames.insert(new.clone(), content);
        }
        if let Some(image) = self.canvas.images.remove(&old)
            && !matches!(image, FrameImage::Drawing | FrameImage::PreparingVector)
        {
            self.canvas.images.insert(new, image);
        }
    }

    pub(in super::super) fn canvas_notice(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let failed =
            self.canvas_editor.pending.iter().find(|(_, draft)| {
                draft.buffer.save_error.is_some() || draft.buffer.error.is_some()
            });
        let message = failed
            .and_then(|(_, d)| d.buffer.save_error.as_ref().or(d.buffer.error.as_ref()))
            .or(self.canvas_editor.error.as_ref())?;
        let mut actions = Vec::new();
        if let Some((path, draft)) = failed {
            let (copy, reload, retry) = (path.clone(), path.clone(), path.clone());
            if draft.buffer.has_conflict() {
                actions.extend([
                    ghost_button("canvas-copy-draft")
                        .label("Save draft copy")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.export_canvas_draft(&copy, cx)),
                        )
                        .into_any_element(),
                    ghost_button("canvas-use-latest")
                        .label("Use latest")
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.reload_canvas_draft(&reload, cx)
                            }),
                        )
                        .into_any_element(),
                ]);
            } else {
                actions.push(
                    ghost_button("canvas-retry")
                        .label("Retry save")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.flush_canvas_frame(&retry, cx)),
                        )
                        .into_any_element(),
                );
            }
        }
        Some(notice_line(message.clone(), true, actions, &rush))
    }

    fn reload_canvas_draft(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let Some(draft) = self.canvas_editor.pending.get_mut(path) else {
            return;
        };
        if draft.buffer.saving || draft.buffer.reading {
            return;
        }
        draft.buffer.reading = true;
        let generation = draft.buffer.generation;
        let path = path.to_owned();
        let target = path.clone();
        let space = self.space_id.clone();
        let path_epoch = self.path_epoch;
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&space, &target).await },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                let Some(draft) = this.canvas_editor.pending.get_mut(&path) else {
                    return;
                };
                draft.buffer.reading = false;
                if generation != draft.buffer.generation {
                    return;
                }
                match result {
                    Ok(response)
                        if !response.file.truncated
                            && !response.file.binary
                            && response.file.content.is_some()
                            && response.file.modified_at.is_some() =>
                    {
                        let content = response.file.content.unwrap();
                        this.rekey_frame(
                            &path,
                            &response.file.modified_at.unwrap(),
                            content.len() as u64,
                        );
                        if let Some(frame) = this.canvas_frame(&path) {
                            let key = frame_key(frame);
                            this.canvas.frames.insert(
                                key.clone(),
                                FrameContent::Ready {
                                    parsed: parse_frame(&content, FrameKind::Svg),
                                    content,
                                },
                            );
                            this.canvas.images.remove(&key);
                        }
                        this.canvas_editor.pending.remove(&path);
                        this.canvas_editor.invalidate_history(&path);
                        if this.canvas.selected_frame.as_deref() == Some(&path) {
                            this.canvas.selected_layer = None;
                        }
                        this.canvas_editor.epoch += 1;
                        this.draw_next(cx);
                        this.sync_selection(cx);
                    }
                    Err(err) if err.status_code == Some(404) => {
                        this.canvas_editor.pending.remove(&path);
                        this.canvas_editor.invalidate_history(&path);
                        this.canvas.select_frame(None);
                        this.canvas_editor.epoch += 1;
                        this.load_canvas(cx);
                        this.sync_selection(cx);
                    }
                    _ => {
                        draft.buffer.save_error = Some(
                            "Could not load the shared frame. Your draft is still open.".into(),
                        )
                    }
                }
            },
        );
    }

    pub(in super::super) fn has_exportable_canvas_frame(&self) -> bool {
        self.canvas_editor
            .pending
            .keys()
            .next()
            .or(self.canvas.selected_frame.as_ref())
            .is_some_and(|path| self.canvas_source(path).is_ok())
    }

    pub(in super::super) fn export_first_canvas_draft(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .canvas_editor
            .pending
            .keys()
            .next()
            .cloned()
            .or_else(|| self.canvas.selected_frame.clone())
        else {
            return;
        };
        self.export_canvas_draft(&path, cx);
    }

    fn export_canvas_draft(&mut self, path: &str, cx: &mut Context<Self>) {
        let Ok(source) = self.canvas_source(path).map(str::to_owned) else {
            return;
        };
        let dir = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
        let name = format!("{} (draft).svg", file_name(path).trim_end_matches(".svg"));
        let target = path.to_owned();
        let path_epoch = self.path_epoch;
        let choice = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = choice.await else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    use std::io::Write;
                    std::fs::File::create_new(path)?.write_all(source.as_bytes())
                })
                .await;
            if let Err(err) = result {
                let _ = this.update(cx, |view, cx| {
                    if view.path_epoch != path_epoch {
                        return;
                    }
                    view.canvas_editor.error =
                        Some(format!("Could not save the draft copy: {err}"));
                    if let Some(draft) = view.canvas_editor.pending.get_mut(&target) {
                        draft.buffer.save_error = view.canvas_editor.error.take();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
