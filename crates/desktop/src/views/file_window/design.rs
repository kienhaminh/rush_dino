//! The local canvas draft and its revision-checked Space writes.
use std::collections::{HashMap, VecDeque};

use super::{FileWindow, spawn_api};
use crate::models::canvas::edit::{self, Property, ShapeKind};
use crate::models::canvas::{
    CanvasFrame, FrameContent, FrameImage, FrameKind, find_layer, frame_key, parse_frame,
};
use crate::models::spaces::{NewFileKind, file_name};
use crate::theme::TypeScale as _;
use crate::theme::{RushTheme, TYPE_MICRO, ghost_button};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _,
};
use gpui_component::h_flex;

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Panel {
    #[default]
    Design,
    Team,
}

#[derive(Default)]
pub(super) struct DesignState {
    pub(super) panel: Panel,
    pub(super) open: Option<bool>,
    pub(super) narrow: bool,
    pub(super) reading: bool,
    pub(super) epoch: u64,
    /// Keyed by the listing entry. Conditional writes use the token from the content read.
    pub(super) versions: HashMap<String, String>,
    pub(super) pending_selection: Option<(String, String)>,
    pending: HashMap<String, Draft>,
    history: History,
    creating: bool,
    pub(super) error: Option<String>,
    #[cfg(feature = "visual-snapshot")]
    pub(super) fixture: bool,
}

#[derive(Default)]
struct Draft {
    generation: u64,
    sending: bool,
    conflict: bool,
    error: Option<String>,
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

impl DesignState {
    pub(super) fn dirty(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(super) fn conflict(&self) -> bool {
        self.pending.values().any(|p| p.conflict)
    }
    pub(super) fn invalidate_history(&mut self, path: &str) {
        if self.history.path == path {
            self.history = History::default();
        }
    }
}

impl FileWindow {
    fn design_frame(&self, path: &str) -> Option<&CanvasFrame> {
        self.canvas
            .detail
            .as_ref()?
            .pages
            .iter()
            .flat_map(|p| &p.frames)
            .find(|f| f.path == path)
    }

    pub(super) fn design_source(&self, path: &str) -> Result<&str, String> {
        let frame = self.design_frame(path).ok_or("Choose a frame first.")?;
        if frame.kind != FrameKind::Svg {
            return Err("This frame is edited through the team chat.".into());
        }
        match self.canvas.frames.get(&frame_key(frame)) {
            Some(FrameContent::Ready { content, .. }) => Ok(content),
            _ => Err("Wait for the frame to finish loading.".into()),
        }
    }

    pub(super) fn show_design_properties(&mut self, cx: &mut Context<Self>) {
        if !self.design.narrow || self.design.open == Some(true) {
            self.design.panel = Panel::Design;
            self.design.open = Some(true);
        }
        cx.notify();
    }

    pub(super) fn design_selection_context(&self) -> Option<String> {
        let path = self.canvas.selected_frame.as_deref()?;
        let frame = self.design_frame(path)?;
        let Some(id) = self.canvas.selected_layer.as_deref() else {
            return Some(path.into());
        };
        let layer = find_layer(&self.canvas.parsed(frame)?.layers, id)?;
        let element_id = layer
            .element_id
            .as_deref()
            .map(|value| format!(", id={value:?}"))
            .unwrap_or_default();
        Some(format!(
            "{path} · {} ({}{}, outline {id}, opening tag at UTF-8 bytes {}..{})",
            layer.name, layer.tag, element_id, layer.span.start, layer.span.open_end
        ))
    }

    pub(super) fn canvas_is_creating(&self) -> bool {
        self.design.creating
    }

    pub(super) fn create_canvas_frame(&mut self, cx: &mut Context<Self>) {
        if self.design.creating {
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
        self.design.creating = true;
        let space = self.space_id.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_new_file(&space, &parent, &name, NewFileKind::SvgFrame)
                    .await
            },
            move |this, result, cx| {
                this.design.creating = false;
                match result {
                    Ok(_) => {
                        this.design.epoch += 1;
                        this.design.error = None;
                        this.design.pending_selection = Some((folder, path));
                    }
                    Err(err) => this.design.error = Some(err.message),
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
        let new = edit::set_property(self.design_source(&path)?, &id, prop, value)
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
                .design_frame(&path)
                .ok_or("Choose an SVG frame first.")?;
            let parsed = self
                .canvas
                .parsed(frame)
                .ok_or("Wait for the frame to load.")?;
            let offset = (parsed.layers.len() % 7) as f64 * 12.0;
            let x = (parsed.size.width * 0.25 + offset).min(parsed.size.width * 0.85);
            let y = (parsed.size.height * 0.25 + offset).min(parsed.size.height * 0.85);
            let (source, id) = edit::add_shape(self.design_source(&path)?, kind, x, y)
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
            self.show_design_properties(cx);
            Ok(())
        })();
        self.design.error = result.err();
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
            .design_source(&path)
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
        self.design.error = result.err();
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
            .design_source(path)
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
        self.design.error = result.err();
        cx.notify();
    }

    pub(super) fn change_canvas(
        &mut self,
        path: &str,
        next: Snapshot,
        record: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let frame = self.design_frame(path).ok_or("Choose a frame first.")?;
        let key = frame_key(frame);
        if !self.design.versions.contains_key(&key) {
            return Err("Reload this frame before editing.".into());
        }
        if next.source.len() as u64 > crate::models::canvas::MAX_FRAME_BYTES {
            return Err("This edit exceeds the 1 MiB editable frame size.".into());
        }
        let prev = self.design_source(path)?;
        if prev == next.source {
            return Ok(());
        }
        if record {
            let previous = Snapshot {
                source: prev.to_owned(),
                layer: self.canvas.selected_layer.clone(),
            };
            self.design.history.record(path, previous);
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
        self.design.epoch += 1;
        self.design.error = None;
        let draft = self.design.pending.entry(path.into()).or_default();
        draft.generation += 1;
        #[cfg(feature = "visual-snapshot")]
        if self.design.fixture {
            self.design.pending.remove(path);
        }
        self.flush_canvas_frame(path, cx);
        self.draw_next(cx);
        self.sync_composer(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn canvas_can_undo(&self, redo: bool) -> bool {
        let history = &self.design.history;
        self.canvas.selected_frame.as_deref() == Some(&history.path)
            && if redo {
                !history.after.is_empty()
            } else {
                !history.before.is_empty()
            }
    }

    pub(super) fn canvas_undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if !self.canvas_can_undo(redo) {
            return;
        }
        let path = self.design.history.path.clone();
        let Ok(source) = self.design_source(&path).map(str::to_owned) else {
            return;
        };
        let current = Snapshot {
            source,
            layer: self.canvas.selected_layer.clone(),
        };
        if let Some(next) = self.design.history.step(redo, current) {
            self.design.error = self.change_canvas(&path, next, false, cx).err();
        }
    }

    pub(super) fn save_canvas(&mut self, cx: &mut Context<Self>) {
        for path in self.design.pending.keys().cloned().collect::<Vec<_>>() {
            self.flush_canvas_frame(&path, cx);
        }
    }

    fn flush_canvas_frame(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let Some(frame) = self.design_frame(path) else {
            return;
        };
        let key = frame_key(frame);
        let Some(version) = self.design.versions.get(&key).cloned() else {
            return;
        };
        let Some(FrameContent::Ready { content, .. }) = self.canvas.frames.get(&key) else {
            return;
        };
        let Some(draft) = self.design.pending.get_mut(path) else {
            return;
        };
        if draft.sending || draft.conflict {
            return;
        }
        draft.sending = true;
        draft.error = None;
        let generation = draft.generation;
        let content = content.clone();
        let bytes = content.len() as u64;
        let space = self.space_id.clone();
        let target = path.to_string();
        let path = target.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_write_file(&space, &target, content, Some(version))
                    .await
            },
            move |this, result, cx| {
                let Some(draft) = this.design.pending.get_mut(&path) else {
                    return;
                };
                draft.sending = false;
                match result {
                    Ok(reply) => {
                        let Some(version) = reply.get("modifiedAt").and_then(|v| v.as_str()) else {
                            draft.error = Some("Could not confirm the saved revision.".into());
                            draft.conflict = true;
                            this.close_after_save = false;
                            return;
                        };
                        let newest = generation == draft.generation;
                        this.rekey_frame(&path, version, bytes);
                        this.design.epoch += 1;
                        if newest {
                            this.design.pending.remove(&path);
                        } else {
                            this.flush_canvas_frame(&path, cx);
                        }
                        if this.close_after_save && !this.design.dirty() {
                            this.close_confirmed = true;
                            let _ = this.window_handle.update(cx, |_, w, _| w.remove_window());
                        }
                    }
                    Err(err) => {
                        this.close_after_save = false;
                        draft.conflict = err.status_code == Some(409);
                        draft.error = Some(if draft.conflict {
                            format!(
                                "{} changed on the server. Your draft is still open.",
                                file_name(&path)
                            )
                        } else {
                            err.message
                        });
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
        self.design.versions.remove(&old);
        self.design.versions.insert(new.clone(), version.into());
        if let Some(content) = self.canvas.frames.remove(&old) {
            self.canvas.frames.insert(new.clone(), content);
        }
        if let Some(image) = self.canvas.images.remove(&old)
            && !matches!(image, FrameImage::Drawing | FrameImage::PreparingVector)
        {
            self.canvas.images.insert(new, image);
        }
    }

    pub(super) fn design_notice(&self, rush: RushTheme, cx: &Context<Self>) -> Option<AnyElement> {
        let failed = self
            .design
            .pending
            .iter()
            .find(|(_, draft)| draft.error.is_some());
        let message = failed
            .and_then(|(_, d)| d.error.as_ref())
            .or(self.design.error.as_ref())?;
        Some(
            h_flex()
                .flex_shrink_0()
                .px_3()
                .py_1()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(message.clone()),
                )
                .when_some(failed, |row, (path, draft)| {
                    if draft.conflict {
                        let copy = path.clone();
                        let reload = path.clone();
                        row.child(
                            ghost_button("design-copy-draft")
                                .label("Save draft copy")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.export_canvas_draft(&copy, cx)
                                })),
                        )
                        .child(
                            ghost_button("design-use-latest")
                                .label("Use latest")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reload_canvas_draft(&reload, cx)
                                })),
                        )
                    } else {
                        let path = path.clone();
                        row.child(ghost_button("design-retry").label("Retry save").on_click(
                            cx.listener(move |this, _, _, cx| this.flush_canvas_frame(&path, cx)),
                        ))
                    }
                })
                .into_any_element(),
        )
    }

    fn reload_canvas_draft(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let Some(draft) = self.design.pending.get_mut(path) else {
            return;
        };
        if draft.sending {
            return;
        }
        draft.sending = true;
        let generation = draft.generation;
        let path = path.to_owned();
        let target = path.clone();
        let space = self.space_id.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&space, &target).await },
            move |this, result, cx| {
                let Some(draft) = this.design.pending.get_mut(&path) else {
                    return;
                };
                draft.sending = false;
                if generation != draft.generation {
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
                        if let Some(frame) = this.design_frame(&path) {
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
                        this.design.pending.remove(&path);
                        this.design.invalidate_history(&path);
                        if this.canvas.selected_frame.as_deref() == Some(&path) {
                            this.canvas.selected_layer = None;
                        }
                        this.design.epoch += 1;
                        this.draw_next(cx);
                        this.sync_composer(cx);
                    }
                    Err(err) if err.status_code == Some(404) => {
                        this.design.pending.remove(&path);
                        this.design.invalidate_history(&path);
                        this.canvas.select_frame(None);
                        this.design.epoch += 1;
                        this.load_canvas(cx);
                        this.sync_composer(cx);
                    }
                    _ => {
                        draft.error = Some(
                            "Could not load the shared frame. Your draft is still open.".into(),
                        )
                    }
                }
            },
        );
    }

    fn export_canvas_draft(&mut self, path: &str, cx: &mut Context<Self>) {
        let Ok(source) = self.design_source(path).map(str::to_owned) else {
            return;
        };
        let dir = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
        let name = format!("{} (draft).svg", file_name(path).trim_end_matches(".svg"));
        let target = path.to_owned();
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
                    view.design.error = Some(format!("Could not save the draft copy: {err}"));
                    if let Some(draft) = view.design.pending.get_mut(&target) {
                        draft.error = view.design.error.take();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
