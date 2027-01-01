//! A canvas: its pages and layers in a list, its frames on a board, what is picked beside it.
//! Where this computer can run pages the frames run on the board (`live.rs`), and everything is
//! done on them. Elsewhere, and when they fail to, the app draws pictures of them and edits only
//! simple shapes of SVG frames, which is what is in this file.

mod arrange;
mod board;
mod cursors;
mod deck;
#[cfg(all(test, feature = "visual-snapshot"))]
mod deck_tests;
mod editor;
mod export;
mod fields;
mod inspector;
mod live;
#[cfg(all(test, feature = "visual-snapshot"))]
mod live_tests;
#[cfg(target_os = "macos")]
mod present;
#[cfg(target_os = "macos")]
mod running;
mod shared;
mod styles;
mod vector_paint;
mod versions;

pub(super) use editor::CanvasEditorState;
pub(super) use fields::Fields;
pub(super) use inspector::Inspector;
pub(super) use live::Live;

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img,
    prelude::FluentBuilder as _, px, white,
};
use gpui_component::{Disableable as _, Icon, Selectable as _, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{FilePage, header::KindActions, piece_id, spawn_api};
use crate::client::ApiError;
use crate::models::canvas::edit::{self, Property, ShapeKind};
use crate::models::canvas::{
    CanvasFrame, FrameContent, FrameDrawing, FrameImage, FrameKind, LayerKind, MAX_FRAME_BYTES,
    ZOOM_LEVELS, find_layer, frame_key, key_path, parse_frame,
};
use crate::theme::TypeScale as _;
use crate::theme::{
    DOCK_CLEARANCE, RADIUS_PILL, RADIUS_SM, RushTheme, SmoothDiv, SmoothHoverExt as _, TYPE_BODY,
    TYPE_MICRO, TYPE_SECONDARY, action_icon, dock, dock_gap, dock_number, secondary_button,
};
use editor::Snapshot;
use gpui::Window;

/// How long one frame may take to draw before it shows as failed.
const DRAW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// Canvas units of empty space around the frames.
const MARGIN: f32 = 60.0;
/// Room above each frame for its name.
const LABEL_SPACE: f32 = 20.0;
const SIDEBAR_WIDTH: f32 = 220.0;
const MIN_BOARD_WIDTH: f32 = 440.0;
const INSPECTOR_WIDTH: f32 = 272.0;
/// The page width from which Properties opens by itself: the board between it and the layers
/// still shows a frame whole.
pub(super) const INSPECTOR_FROM: f32 = SIDEBAR_WIDTH + INSPECTOR_WIDTH + 600.0;

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Panel {
    #[default]
    Properties,
    Team,
}

impl Panel {
    pub(super) fn width(self) -> f32 {
        match self {
            Self::Properties => INSPECTOR_WIDTH,
            Self::Team => super::team::TEAM_WIDTH,
        }
    }

    pub(super) fn fits_with_layers(self, page: f32) -> bool {
        page - SIDEBAR_WIDTH - self.width() >= MIN_BOARD_WIDTH
    }
}

#[derive(Default)]
pub(super) struct BoardState {
    pub(super) layers_open: Option<bool>,
    drag: Option<BoardDrag>,
    pub(super) scroll: gpui::ScrollHandle,
    raster_generation: u64,
    pub(super) raster_density: f64,
}

struct BoardDrag {
    path: String,
    layer: String,
    start: gpui::Point<gpui::Pixels>,
    delta: (f64, f64),
    zoom: f64,
    resizable: Option<(f64, f64, f64, f64)>,
    operation: DragOperation,
}

#[derive(Clone, Copy)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

enum DragOperation {
    Move {
        source: String,
    },
    Resize {
        corner: Corner,
        bounds: (f64, f64, f64, f64),
        source: String,
    },
}

fn pointer_delta(
    position: gpui::Point<gpui::Pixels>,
    start: gpui::Point<gpui::Pixels>,
    zoom: f64,
) -> (f64, f64) {
    let coordinate =
        |value: gpui::Pixels| ((f64::from(f32::from(value)) / zoom) * 1000.0).round() / 1000.0;
    (
        coordinate(position.x - start.x),
        coordinate(position.y - start.y),
    )
}

fn editable_bounds(source: &str, id: &str) -> Option<(f64, f64, f64, f64)> {
    let inspected = edit::inspect(source, id).ok()?;
    resize_bounds(&inspected)
}

fn resize_bounds(inspected: &edit::EditableLayer) -> Option<(f64, f64, f64, f64)> {
    if !inspected.geometry_editable
        || !matches!(inspected.kind, ShapeKind::Rect | ShapeKind::Ellipse)
    {
        return None;
    }
    let bounds = (
        inspected.x?,
        inspected.y?,
        inspected.width?,
        inspected.height?,
    );
    (bounds.2 >= 1.0 && bounds.3 >= 1.0).then_some(bounds)
}

fn resized_bounds(
    (x, y, w, h): (f64, f64, f64, f64),
    corner: Corner,
    (dx, dy): (f64, f64),
) -> (f64, f64, f64, f64) {
    let left = matches!(corner, Corner::TopLeft | Corner::BottomLeft);
    let top = matches!(corner, Corner::TopLeft | Corner::TopRight);
    let x2 = if left { (x + dx).min(x + w - 1.0) } else { x };
    let y2 = if top { (y + dy).min(y + h - 1.0) } else { y };
    let right = if left {
        x + w
    } else {
        (x + w + dx).max(x + 1.0)
    };
    let bottom = if top {
        y + h
    } else {
        (y + h + dy).max(y + 1.0)
    };
    (x2, y2, right - x2, bottom - y2)
}

impl FilePage {
    pub(super) fn is_editing_canvas_field(&self, cx: &gpui::App) -> bool {
        self.editing_canvas_field(cx)
    }

    pub(super) fn reset_canvas_for_retarget(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layers_open = self.board.layers_open;
        let raster_density = self.board.raster_density;
        self.canvas = crate::models::canvas::CanvasState::default();
        self.board = BoardState {
            layers_open,
            raster_density,
            ..BoardState::default()
        };
        self.canvas_editor.reset_for_retarget();
        self.live.try_again();
        self.fields = Fields::new(self.kind, window, cx);
        self.inspector = Inspector::new(self.kind, window, cx);
    }

    pub(super) fn load_canvas(&mut self, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        self.save_slides_again(cx);
        if self.canvas_editor.reading || self.canvas_editor.dirty() || self.editing_canvas_field(cx)
        {
            return;
        }
        self.canvas_editor.reading = true;
        let epoch = self.canvas_editor.epoch;
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_canvas(&id, &path).await },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                this.canvas_editor.reading = false;
                if this.detached_reason.is_some()
                    || this.canvas_editor.epoch != epoch
                    || this.canvas_editor.dirty()
                    || this.editing_canvas_field(cx)
                {
                    return;
                }
                match result {
                    Ok(detail) => {
                        let first_open = this.canvas.detail.is_none();
                        let revisions: std::collections::HashMap<_, _> = detail
                            .pages
                            .iter()
                            .flat_map(|page| &page.frames)
                            .map(|frame| (frame.path.as_str(), frame_key(frame)))
                            .collect();
                        for old in this
                            .canvas
                            .detail
                            .iter()
                            .flat_map(|detail| &detail.pages)
                            .flat_map(|page| &page.frames)
                        {
                            if revisions.get(old.path.as_str()) != Some(&frame_key(old)) {
                                this.canvas_editor.history.forget(&old.path);
                                if this.canvas.selected_frame.as_ref() == Some(&old.path) {
                                    this.canvas.selected_layer = None;
                                    this.board.drag = None;
                                    if !revisions.contains_key(old.path.as_str()) {
                                        this.canvas.selected_frame = None;
                                    }
                                }
                            }
                        }
                        let placed = this.canvas.placed();
                        let slide = this.canvas.slide.clone();
                        let added = this.canvas.apply_detail(detail);
                        if this.canvas.slide != slide {
                            this.live.let_go();
                        }
                        this.note_moved_frames(&placed);
                        this.canvas_editor
                            .versions
                            .retain(|key, _| this.canvas.frames.contains_key(key));
                        if let Some((page, mut paths)) = this.canvas_editor.pending_selection.take()
                        {
                            this.canvas.select_page(Some(page));
                            let shown = this.canvas.page().map(|page| &page.frames);
                            paths.retain(|path| {
                                shown.is_some_and(|shown| shown.iter().any(|f| &f.path == path))
                            });
                            this.canvas.select_frames(paths);
                            this.live.let_go();
                            this.live.reveal = true;
                        } else if first_open && !this.live.runs() {
                            // The board starts with all of the canvas and nothing picked.
                            let first = this
                                .canvas
                                .page()
                                .and_then(|p| p.frames.first())
                                .map(|f| f.path.clone());
                            this.canvas.select_frame(first);
                        }
                        this.note_new_frames(added);
                        this.load_frames(cx);
                        this.load_frame_versions(cx);
                    }
                    // A reread that fails keeps the canvas shown.
                    Err(_) if this.canvas.detail.is_some() => {}
                    Err(err) => this.canvas.error = Some(err.message),
                }
                this.sync_selection(cx);
            },
        );
    }

    /// Reads the shown page's frames that are not read yet; frames over the file API’s read limit are skipped.
    fn load_frames(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let canvas = &self.canvas;
        let wanted: Vec<CanvasFrame> = canvas
            .page()
            .map(|p| {
                p.frames
                    .iter()
                    .filter(|f| {
                        f.bytes <= MAX_FRAME_BYTES && !canvas.frames.contains_key(&frame_key(f))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for frame in wanted {
            let key = frame_key(&frame);
            self.canvas
                .frames
                .insert(key.clone(), FrameContent::Loading);
            let (api, id, path, kind) = (
                api.clone(),
                self.space_id.clone(),
                frame.path.clone(),
                frame.kind,
            );
            let path_epoch = self.path_epoch;
            spawn_api(
                &self.app_state,
                cx,
                async move {
                    let file = api.space_read_file(&id, &path).await?.file;
                    let frame = file
                        .content
                        .filter(|_| !file.binary && !file.truncated)
                        .map(|content| {
                            let parsed = parse_frame(&content, kind);
                            (content, parsed, file.modified_at)
                        });
                    Ok::<_, ApiError>(frame)
                },
                move |this, result, cx| {
                    if this.path_epoch != path_epoch
                        || !matches!(this.canvas.frames.get(&key), Some(FrameContent::Loading))
                    {
                        return;
                    }
                    let content = match result {
                        Ok(Some((content, parsed, version))) => {
                            if let Some(version) = version {
                                this.canvas_editor.versions.insert(key.clone(), version);
                            }
                            FrameContent::Ready { content, parsed }
                        }
                        _ => FrameContent::Failed,
                    };
                    this.canvas.frames.insert(key.clone(), content);
                    this.note_frame_read(&key);
                    this.draw_next(cx);
                },
            );
        }
        self.draw_next(cx);
    }

    /// Draws the shown page's next read frame that has no drawing yet, one at a time. Frames that
    /// run draw themselves.
    pub(super) fn draw_next(&mut self, cx: &mut Context<Self>) {
        let canvas = &mut self.canvas;
        if canvas.drawing || self.live.runs() {
            return;
        }
        let next = canvas.placed().into_iter().find_map(|placed| {
            let key = frame_key(&placed.frame);
            if !matches!(
                canvas.images.get(&key),
                None | Some(FrameImage::NeedsBitmap)
            ) {
                return None;
            }
            match canvas.frames.get(&key) {
                Some(FrameContent::Ready { content, .. }) => {
                    Some((key, placed.frame.kind, content.clone(), placed.size))
                }
                _ => None,
            }
        });
        let Some((key, kind, content, size)) = next else {
            return;
        };
        canvas.drawing = true;
        if kind == FrameKind::Svg && !canvas.images.contains_key(&key) {
            canvas
                .images
                .insert(key.clone(), FrameImage::PreparingVector);
            let scene = cx.background_executor().spawn(async move {
                crate::models::canvas::vector::VectorScene::from_svg(&content).map(Arc::new)
            });
            let path_epoch = self.path_epoch;
            cx.spawn(async move |this, cx| {
                let scene = scene.await;
                let _ = this.update(cx, |this, cx| {
                    if this.path_epoch != path_epoch {
                        return;
                    }
                    let canvas = &mut this.canvas;
                    canvas.drawing = false;
                    if matches!(canvas.images.get(&key), Some(FrameImage::PreparingVector)) {
                        let image = match scene {
                            Some(scene) => {
                                canvas.stale_images.remove(key_path(&key));
                                FrameImage::Ready(FrameDrawing::Vector(scene))
                            }
                            None => FrameImage::NeedsBitmap,
                        };
                        canvas.images.insert(key, image);
                    }
                    this.draw_next(cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        canvas.images.insert(key.clone(), FrameImage::Drawing);
        let generation = self.board.raster_generation;
        let scale = canvas.zoom() * self.board.raster_density.max(1.0);
        let drawn = match kind {
            FrameKind::Html => {
                crate::render::frame::render_html_at_scale(&content, size.width, size.height, scale)
            }
            FrameKind::Svg => {
                crate::render::frame::render_svg_at_scale(&content, size.width, size.height, scale)
            }
        };
        let path_epoch = self.path_epoch;
        cx.spawn(async move |this, cx| {
            // A frame that never finishes drawing must not hold up the others.
            let timeout = cx.background_executor().timer(DRAW_TIMEOUT);
            let result = match futures::future::select(drawn, timeout).await {
                futures::future::Either::Left((Ok(result), _)) => result,
                futures::future::Either::Left((Err(_), _)) => {
                    Err("The frame could not be drawn.".to_owned())
                }
                futures::future::Either::Right(_) => {
                    Err("The frame took too long to draw.".to_owned())
                }
            };
            let _ = this.update(cx, |this, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                let canvas = &mut this.canvas;
                canvas.drawing = false;
                if this.board.raster_generation == generation
                    && matches!(canvas.images.get(&key), Some(FrameImage::Drawing))
                {
                    canvas.stale_images.remove(key_path(&key));
                    let image = match result {
                        Ok(png) => FrameImage::Ready(FrameDrawing::Bitmap(Arc::new(
                            gpui::Image::from_bytes(gpui::ImageFormat::Png, png),
                        ))),
                        Err(err) => FrameImage::Failed(err),
                    };
                    canvas.images.insert(key, image);
                }
                this.draw_next(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn select_page(&mut self, folder: String, cx: &mut Context<Self>) {
        self.canvas.select_page(Some(folder));
        self.live.let_go();
        self.load_frames(cx);
        self.load_frame_versions(cx);
        self.sync_selection(cx);
        cx.notify();
    }

    fn select_frame(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.canvas.select_frame(path);
        self.show_pick_on_board(cx);
        self.sync_selection(cx);
        cx.notify();
    }

    fn show_pick_on_board(&mut self, cx: &mut Context<Self>) {
        self.live.let_go();
        self.tell_pick(true);
        self.load_frame_versions(cx);
    }

    /// The keyboard goes to the board, wherever it is drawn.
    fn focus_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if let Some(web) = &self.live.web {
            web.focus(window, cx);
            self.live.tell("focus", &serde_json::json!({}));
            return;
        }
        window.focus(&self.focus, cx);
    }

    fn select_layer(&mut self, path: String, layer: String, cx: &mut Context<Self>) {
        self.canvas.select_layer(&path, &layer);
        self.show_pick_on_board(cx);
        self.sync_selection(cx);
        cx.notify();
    }

    fn step_zoom(&mut self, inward: bool, cx: &mut Context<Self>) {
        let zoom = self.canvas.zoom();
        self.canvas.zoom = if inward {
            ZOOM_LEVELS
                .iter()
                .copied()
                .find(|z| *z > zoom + 0.001)
                .unwrap_or(*ZOOM_LEVELS.last().unwrap())
        } else {
            ZOOM_LEVELS
                .iter()
                .rev()
                .copied()
                .find(|z| *z < zoom - 0.001)
                .unwrap_or(ZOOM_LEVELS[0])
        };
        if self.canvas.zoom() != zoom {
            self.anchor_canvas_zoom(zoom);
            self.redraw_for_zoom(cx);
        }
        cx.notify();
    }

    fn anchor_canvas_zoom(&self, old_zoom: f64) {
        let viewport = self.board.scroll.bounds().size;
        let offset = self.board.scroll.offset();
        let selected_center = self.canvas.selected_layer.as_ref().and_then(|_| {
            let path = self.canvas.selected_frame.as_ref()?;
            let placed = self
                .canvas
                .placed()
                .into_iter()
                .find(|placed| &placed.frame.path == path)?;
            let (x, y, w, h) = self.canvas.selection_bounds(&placed.frame)?;
            Some((placed.x + x + w / 2.0, placed.y + y + h / 2.0))
        });
        let axis =
            |current: gpui::Pixels, extent: gpui::Pixels, margin: f32, selected: Option<f64>| {
                let extent = f64::from(f32::from(extent));
                let origin = f64::from(f32::from(current) + margin);
                let position = selected.unwrap_or_else(|| (extent / 2.0 - origin) / old_zoom);
                let screen = origin + position * old_zoom;
                let anchor = if (0.0..=extent).contains(&screen) {
                    screen
                } else {
                    extent / 2.0
                };
                px((anchor - f64::from(margin) - position * self.canvas.zoom()).min(0.0) as f32)
            };
        self.board.scroll.set_offset(gpui::point(
            axis(
                offset.x,
                viewport.width,
                MARGIN,
                selected_center.map(|p| p.0),
            ),
            axis(
                offset.y,
                viewport.height,
                MARGIN + LABEL_SPACE,
                selected_center.map(|p| p.1),
            ),
        ));
    }

    fn redraw_for_zoom(&mut self, cx: &mut Context<Self>) {
        self.board.raster_generation = self.board.raster_generation.wrapping_add(1);
        for (key, image) in &mut self.canvas.images {
            match image {
                // Compiling and painting geometry do not depend on zoom or display density.
                FrameImage::PreparingVector | FrameImage::Ready(FrameDrawing::Vector(_)) => {
                    continue;
                }
                FrameImage::Ready(bitmap) => {
                    self.canvas
                        .stale_images
                        .insert(key_path(key).to_owned(), bitmap.clone());
                }
                _ => {}
            }
            *image = FrameImage::NeedsBitmap;
        }
        self.draw_next(cx);
    }

    fn finish_board_drag(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        if let Some(mut drag) = self.board.drag.take() {
            drag.delta = pointer_delta(position, drag.start, drag.zoom);
            if drag.delta.0.abs() > 0.5 || drag.delta.1.abs() > 0.5 {
                match drag.operation {
                    DragOperation::Move { source } => {
                        if self
                            .canvas_source(&drag.path)
                            .is_ok_and(|current| current == source)
                        {
                            self.move_canvas_layer(
                                &drag.path,
                                &drag.layer,
                                drag.delta.0,
                                drag.delta.1,
                                cx,
                            );
                        }
                    }
                    DragOperation::Resize {
                        corner,
                        bounds,
                        source,
                    } => {
                        if self.canvas.selected_frame.as_deref() == Some(&drag.path)
                            && self.canvas.selected_layer.as_deref() == Some(&drag.layer)
                            && self
                                .canvas_source(&drag.path)
                                .is_ok_and(|current| current == source)
                        {
                            let (x, y, width, height) = resized_bounds(bounds, corner, drag.delta);
                            let result = [
                                (Property::Width, width),
                                (Property::Height, height),
                                (Property::X, x),
                                (Property::Y, y),
                            ]
                            .into_iter()
                            .try_fold(source, |text, (property, value)| {
                                edit::set_property(&text, &drag.layer, property, &value.to_string())
                                    .map_err(|e| e.to_string())
                            })
                            .and_then(|source| {
                                self.change_canvas(
                                    &drag.path,
                                    Snapshot {
                                        source,
                                        layer: Some(drag.layer),
                                    },
                                    true,
                                    cx,
                                )
                            });
                            self.canvas_editor.error = result.err();
                        }
                    }
                }
            }
            cx.notify();
        }
    }

    pub(super) fn render_canvas(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.width;
        let right_open = self.canvas_panel_open();
        let layers_open = self.board.layers_open.unwrap_or(width >= 940.0)
            && (!right_open || self.canvas_editor.panel.fits_with_layers(width));
        let empty = self.is_deck() && self.canvas.slides().is_empty();
        let sidebar = (layers_open && !empty).then(|| {
            if self.is_deck() {
                self.render_slide_list(rush, window, cx)
            } else {
                self.render_canvas_sidebar(rush, cx)
            }
        });
        let notes = self.render_notes(rush, window, cx);
        let beside = |board: AnyElement| {
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(div().w_full().flex_1().min_h_0().child(board))
                .children(notes)
        };
        let placed = self.canvas.on_board();
        if self.live.runs() {
            let running = self.render_running_board(&placed, layers_open, rush, window, cx);
            return h_flex()
                .size_full()
                .children(sidebar)
                .child(beside(running))
                .into_any_element();
        }
        let density = f64::from(window.scale_factor());
        if self.board.raster_density != density {
            self.board.raster_density = density;
            self.redraw_for_zoom(cx);
        }
        let zoom = self.canvas.zoom() as f32;
        let cursors = self.render_cursors(
            &placed,
            (MARGIN, MARGIN + LABEL_SPACE),
            zoom,
            rush,
            window,
            cx,
        );
        let entity = cx.entity().downgrade();
        let mouse_events = gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let moving = entity.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase != gpui::DispatchPhase::Capture {
                        return;
                    }
                    let _ = moving.update(cx, |this, cx| {
                        if let Some(drag) = &mut this.board.drag {
                            if event.pressed_button != Some(MouseButton::Left) {
                                this.board.drag = None;
                            } else {
                                drag.delta = pointer_delta(event.position, drag.start, drag.zoom);
                            }
                            cx.notify();
                        }
                    });
                });
                let releasing = entity.clone();
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase != gpui::DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let _ = releasing.update(cx, |this, cx| {
                        if this.board.drag.is_some() {
                            this.finish_board_drag(event.position, cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_full();
        h_flex()
            .relative()
            .size_full()
            .child(mouse_events)
            .children(sidebar)
            .child(beside(self.render_board(cursors, layers_open, rush, cx)))
            .into_any_element()
    }

    fn render_canvas_sidebar(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let canvas = &self.canvas;
        let shown = canvas.page().map(|p| p.folder.clone());
        let section_label = |text: &'static str| {
            div()
                .h(px(28.0))
                .mt(px(6.0))
                .px_2()
                .flex()
                .items_center()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child(text)
        };
        let pages = canvas
            .detail
            .as_ref()
            .map(|d| d.pages.clone())
            .unwrap_or_default();
        let page_rows = pages.into_iter().enumerate().map(|(ix, page)| {
            let active = shown.as_deref() == Some(page.folder.as_str());
            let folder = page.folder.clone();
            row(
                piece_id("canvas-page", ix),
                KitIcon::Hash,
                page.name.clone(),
                RowKind::Page,
                active,
                rush,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.select_page(folder.clone(), cx)))
        });
        let mut layer_rows: Vec<AnyElement> = Vec::new();
        for (fx, placed) in canvas.placed().into_iter().enumerate() {
            let path = placed.frame.path.clone();
            let frame_active = canvas.is_picked(&path) && canvas.selected_layer.is_none();
            layer_rows.push(
                row(
                    piece_id("canvas-frame", fx),
                    KitIcon::Hash,
                    placed.frame.name.clone(),
                    RowKind::Layer(0),
                    frame_active,
                    rush,
                )
                .on_click(cx.listener({
                    let path = path.clone();
                    move |this, _, window, cx| {
                        this.focus_board(window, cx);
                        this.select_frame(Some(path.clone()), cx);
                    }
                }))
                .into_any_element(),
            );
            if canvas.selected_frame.as_deref() != Some(path.as_str())
                || !canvas.more_frames.is_empty()
            {
                continue;
            }
            if let Some(parsed) = canvas.parsed(&placed.frame) {
                let layers = board::listed(&parsed.layers, canvas.selected_layer.as_deref());
                for (lx, (depth, layer)) in layers.into_iter().enumerate() {
                    let active = canvas.selected_layer.as_deref() == Some(layer.id.as_str());
                    let (path, id) = (path.clone(), layer.id.clone());
                    layer_rows.push(
                        row(
                            piece_id(&format!("canvas-layer-{fx}"), lx),
                            if layer.tag == "ellipse" {
                                KitIcon::Circle
                            } else {
                                layer_icon(layer.kind)
                            },
                            layer.name.clone(),
                            RowKind::Layer(depth),
                            active,
                            rush,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_board(window, cx);
                            this.select_layer(path.clone(), id.clone(), cx);
                            this.show_canvas_properties(cx);
                        }))
                        .into_any_element(),
                    );
                }
            }
        }
        v_flex()
            .id("canvas-sidebar")
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .p_2()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rush.hair)
            .bg(rush.surface)
            .child(section_label("Pages"))
            .children(page_rows)
            .child(section_label("Layers"))
            .children(layer_rows)
            .into_any_element()
    }

    /// What stands on a board without frames: that it opens, that it cannot, or how to begin.
    fn render_no_frames(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let opened = self.canvas.detail.is_some();
        let said = match (&self.canvas.error, opened) {
            (Some(error), _) => crate::theme::error_line(error, &rush),
            (None, false) if self.is_deck() => {
                crate::theme::loading_line("Opening the slides…", &rush)
            }
            (None, false) => crate::theme::loading_line("Opening the canvas…", &rush),
            (None, true) => v_flex()
                .items_center()
                .gap_3()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(if self.is_deck() {
                    "No slides yet"
                } else {
                    "No frames yet"
                })
                .child(
                    secondary_button("canvas-empty-create")
                        .icon(KitIcon::Plus)
                        .label(if self.is_deck() {
                            "New Slide"
                        } else {
                            "New Frame"
                        })
                        .disabled(self.canvas_is_creating())
                        .on_click(cx.listener(|this, _, _, cx| this.create_canvas_frame(cx))),
                ),
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(said)
            .into_any_element()
    }

    fn new_frame_button(&self) -> crate::theme::ThemeButton {
        let (icon, label) = if self.is_deck() {
            (KitIcon::Presentation, "New Slide")
        } else {
            (KitIcon::PanelsTopLeft, "New Frame")
        };
        action_icon("canvas-add-frame", icon, label)
    }

    fn layers_toggle(&self, layers_open: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = match (self.is_deck(), layers_open) {
            (true, true) => "Hide slides",
            (true, false) => "Show slides",
            (false, true) => "Hide layers",
            (false, false) => "Show layers",
        };
        action_icon("canvas-layers-toggle", KitIcon::PanelLeft, label)
            .selected(layers_open)
            .toggled(layers_open)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.board.layers_open = Some(!layers_open);
                if !layers_open && !this.canvas_editor.panel.fits_with_layers(this.width) {
                    this.canvas_editor.open = Some(false);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The page's frames on the board, with the bots' cursors over them.
    fn render_board(
        &self,
        cursors: Vec<AnyElement>,
        layers_open: bool,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let canvas = &self.canvas;
        let zoom = canvas.zoom() as f32;
        let placed = canvas.on_board();
        let selected = canvas.selected_frame.clone();
        let layer_box = selected.as_ref().and_then(|path| {
            let frame = placed.iter().find(|p| &p.frame.path == path)?;
            canvas.selection_bounds(&frame.frame)
        });
        let mut cursors = Some(cursors);
        let body = if placed.is_empty() {
            div()
                .size_full()
                .child(self.render_no_frames(rush, cx))
                .children(cursors.take().unwrap_or_default())
                .into_any_element()
        } else {
            let width = placed
                .iter()
                .map(|p| (p.x + p.size.width) as f32)
                .fold(0.0, f32::max)
                * zoom
                + MARGIN * 2.0;
            let height = placed
                .iter()
                .map(|p| (p.y + p.size.height) as f32)
                .fold(0.0, f32::max)
                * zoom
                + MARGIN
                + LABEL_SPACE
                + f32::from(DOCK_CLEARANCE);
            let mut children: Vec<AnyElement> = Vec::new();
            for (ix, p) in placed.iter().enumerate() {
                let key = frame_key(&p.frame);
                let shown = if p.frame.bytes > MAX_FRAME_BYTES {
                    Err("Frame exceeds the 1 MiB preview limit".to_owned())
                } else {
                    match (canvas.frames.get(&key), canvas.images.get(&key)) {
                        (Some(FrameContent::Failed), _) => {
                            Err("This frame cannot be read".to_owned())
                        }
                        (_, Some(FrameImage::Ready(image))) => Ok(image.clone()),
                        (_, Some(FrameImage::Failed(err))) => Err(err.clone()),
                        // A changed frame keeps its old drawing until the new one is ready.
                        _ => canvas
                            .stale_images
                            .get(&p.frame.path)
                            .cloned()
                            .ok_or_else(|| "Loading…".to_owned()),
                    }
                };
                let is_selected = selected.as_deref() == Some(p.frame.path.as_str());
                let left = MARGIN + p.x as f32 * zoom;
                let top = MARGIN + LABEL_SPACE + p.y as f32 * zoom;
                let (w, h) = (p.size.width as f32 * zoom, p.size.height as f32 * zoom);
                let path = p.frame.path.clone();
                children.push(
                    div()
                        .id(piece_id("canvas-frame-label", ix))
                        .absolute()
                        .left(px(left))
                        .top(px(top - LABEL_SPACE))
                        .type_size(TYPE_MICRO)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .text_color(if is_selected {
                            rush.accent_text
                        } else {
                            rush.text_subtle
                        })
                        .on_click(cx.listener({
                            let path = path.clone();
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.select_frame(Some(path.clone()), cx)
                            }
                        }))
                        .child(p.frame.name.clone())
                        .into_any_element(),
                );
                let content = match shown {
                    Ok(FrameDrawing::Vector(scene)) => {
                        vector_paint::render(scene).into_any_element()
                    }
                    Ok(FrameDrawing::Bitmap(image)) => img(image)
                        .size_full()
                        .object_fit(ObjectFit::Fill)
                        .into_any_element(),
                    Err(note) => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_3()
                        .text_center()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(note)
                        .into_any_element(),
                };
                let bounds = Rc::new(Cell::new(gpui::Bounds::default()));
                let probe_bounds = bounds.clone();
                let probe = gpui::canvas(move |rect, _, _| probe_bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .left_0()
                    .top_0()
                    .size_full();
                let editable_svg = p.frame.kind == FrameKind::Svg
                    && matches!(canvas.images.get(&key), Some(FrameImage::Ready(_)));
                let pending_image = p.frame.kind == FrameKind::Svg
                    && !editable_svg
                    && canvas.stale_images.contains_key(&path);
                children.push(
                    div()
                        .id(piece_id("canvas-frame-body", ix))
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(w))
                        .h(px(h))
                        .overflow_hidden()
                        .bg(white())
                        .shadow(rush.shadow_float())
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                window.focus(&this.focus, cx);
                                cx.stop_propagation();
                                let origin = bounds.get().origin;
                                let x =
                                    f32::from(event.position.x - origin.x) as f64 / f64::from(zoom);
                                let y =
                                    f32::from(event.position.y - origin.y) as f64 / f64::from(zoom);
                                let hit = if editable_svg || (pending_image && is_selected) {
                                    this.canvas.pick_layer(&key, x, y)
                                } else {
                                    None
                                };
                                // During redraw, only the selected shape has a current outline to grab.
                                if pending_image
                                    && (hit.is_none()
                                        || hit != this.canvas.selected_layer
                                        || !is_selected)
                                {
                                    return;
                                }
                                if let Some(layer) = hit {
                                    this.select_layer(path.clone(), layer.clone(), cx);
                                    this.show_canvas_properties(cx);
                                    if let Ok(source) = this.canvas_source(&path)
                                        && let Ok(inspected) = edit::inspect(source, &layer)
                                        && inspected.geometry_editable
                                    {
                                        let resizable = resize_bounds(&inspected);
                                        let source = source.to_owned();
                                        this.board.drag = Some(BoardDrag {
                                            path: path.clone(),
                                            layer,
                                            start: event.position,
                                            delta: (0.0, 0.0),
                                            zoom: f64::from(zoom),
                                            resizable,
                                            operation: DragOperation::Move { source },
                                        });
                                    }
                                } else {
                                    this.select_frame(Some(path.clone()), cx);
                                }
                            }),
                        )
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(content)
                        .child(probe)
                        .into_any_element(),
                );
                // Handles follow the selected layer's current model bounds even while its new
                // image is drawing. Picking a different shape still requires the current drawing.
                let editable = if is_selected
                    && p.frame.kind == FrameKind::Svg
                    && (editable_svg || canvas.stale_images.contains_key(&p.frame.path))
                    && self
                        .canvas_editor
                        .versions
                        .contains_key(&frame_key(&p.frame))
                {
                    canvas.selected_layer.as_ref().and_then(|id| {
                        let active_drag = self
                            .board
                            .drag
                            .as_ref()
                            .filter(|d| d.path == p.frame.path && d.layer == *id);
                        let bounds = match active_drag {
                            Some(drag) => drag.resizable,
                            None => editable_bounds(self.canvas_source(&p.frame.path).ok()?, id),
                        }?;
                        Some((id.clone(), bounds))
                    })
                } else {
                    None
                };
                let boxed = layer_box.as_ref().filter(|_| is_selected).map(|b| {
                    let bounds = editable.as_ref().map(|(_, bounds)| *bounds).unwrap_or(*b);
                    match self.board.drag.as_ref().filter(|d| d.path == p.frame.path) {
                        Some(BoardDrag {
                            operation: DragOperation::Resize { corner, bounds, .. },
                            delta,
                            ..
                        }) => resized_bounds(*bounds, *corner, *delta),
                        Some(drag) => (
                            bounds.0 + drag.delta.0,
                            bounds.1 + drag.delta.1,
                            bounds.2,
                            bounds.3,
                        ),
                        None => bounds,
                    }
                });
                let outline =
                    boxed.or(is_selected.then_some((0.0, 0.0, p.size.width, p.size.height)));
                if let Some((x, y, bw, bh)) = outline {
                    children.extend(selection(
                        left,
                        top,
                        (x as f32, y as f32, bw as f32, bh as f32),
                        zoom,
                        rush,
                    ));
                    if let Some((id, _)) = &editable {
                        let (l, t, rw, rh) = (
                            left + x as f32 * zoom,
                            top + y as f32 * zoom,
                            bw as f32 * zoom,
                            bh as f32 * zoom,
                        );
                        for (index, (corner, hx, hy)) in [
                            (Corner::TopLeft, l, t),
                            (Corner::TopRight, l + rw, t),
                            (Corner::BottomLeft, l, t + rh),
                            (Corner::BottomRight, l + rw, t + rh),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let (path, id) = (p.frame.path.clone(), id.clone());
                            children.push(
                                div()
                                    .id(piece_id("canvas-resize-handle", index))
                                    .absolute()
                                    .left(px(hx - 6.0))
                                    .top(px(hy - 6.0))
                                    .size(px(12.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this,
                                                  event: &gpui::MouseDownEvent,
                                                  window,
                                                  cx| {
                                                window.focus(&this.focus, cx);
                                                cx.stop_propagation();
                                                if let Ok(source) = this.canvas_source(&path)
                                                    && let Some(bounds) =
                                                        editable_bounds(source, &id)
                                                {
                                                    let source = source.to_owned();
                                                    this.board.drag = Some(BoardDrag {
                                                        path: path.clone(),
                                                        layer: id.clone(),
                                                        start: event.position,
                                                        delta: (0.0, 0.0),
                                                        zoom: f64::from(zoom),
                                                        resizable: Some(bounds),
                                                        operation: DragOperation::Resize {
                                                            corner,
                                                            bounds,
                                                            source,
                                                        },
                                                    });
                                                    cx.notify();
                                                }
                                            },
                                        ),
                                    )
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(
                                        div()
                                            .size(px(7.0))
                                            .bg(white())
                                            .border_2()
                                            .border_color(rush.accent),
                                    )
                                    .into_any_element(),
                            );
                        }
                    }
                }
            }
            div()
                .id("canvas-board-scroll")
                .size_full()
                .overflow_scroll()
                .track_scroll(&self.board.scroll)
                .child(
                    div()
                        .relative()
                        .w(px(width))
                        .h(px(height))
                        .min_w_full()
                        .min_h_full()
                        .child(div().absolute().inset_0().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus, cx);
                                this.select_frame(None, cx);
                            }),
                        ))
                        .children(children)
                        .children(cursors.take().unwrap_or_default()),
                )
                .into_any_element()
        };
        let viewport = Rc::new(Cell::new(gpui::Bounds::default()));
        let probe_viewport = viewport.clone();
        let viewport_probe =
            gpui::canvas(move |rect, _, _| probe_viewport.set(rect), |_, _, _, _| {})
                .absolute()
                .left_0()
                .top_0()
                .size_full();
        let fit_width = placed
            .iter()
            .map(|p| p.x + p.size.width)
            .fold(0.0_f64, f64::max);
        let fit_height = placed
            .iter()
            .map(|p| p.y + p.size.height)
            .fold(0.0_f64, f64::max);
        let editable_frame = placed.iter().map(|placed| &placed.frame).find(|frame| {
            canvas.selected_frame.as_ref() == Some(&frame.path)
                && frame.kind == FrameKind::Svg
                && self.canvas_editor.versions.contains_key(&frame_key(frame))
        });
        let can_edit = editable_frame.is_some();
        let can_delete = editable_frame
            .and_then(|frame| canvas.parsed(frame))
            .and_then(|parsed| find_layer(&parsed.layers, canvas.selected_layer.as_deref()?))
            .is_some_and(|layer| matches!(layer.tag.as_str(), "rect" | "ellipse" | "text"));
        let fit = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let size = viewport.get().size;
            let width = (f64::from(f32::from(size.width)) - f64::from(MARGIN * 2.0)).max(1.0);
            let height = (f64::from(f32::from(size.height))
                - f64::from(MARGIN + LABEL_SPACE)
                - f64::from(f32::from(DOCK_CLEARANCE)))
            .max(1.0);
            let old_zoom = this.canvas.zoom();
            this.canvas.zoom = (width / fit_width.max(1.0))
                .min(height / fit_height.max(1.0))
                .clamp(ZOOM_LEVELS[0], *ZOOM_LEVELS.last().unwrap());
            if this.canvas.zoom() != old_zoom {
                this.redraw_for_zoom(cx);
            }
            this.board.scroll.set_offset(Default::default());
            cx.notify();
        });
        let layers = self.layers_toggle(layers_open, cx);
        let shape = |id: &'static str, icon, label: &'static str, kind: ShapeKind| {
            action_icon(id, icon, label)
                .disabled(!can_edit)
                .on_click(cx.listener(move |this, _, _, cx| this.add_canvas_shape(kind, cx)))
                .into_any_element()
        };
        let tools = [
            layers,
            dock_gap(&rush).into_any_element(),
            self.new_frame_button()
                .disabled(self.canvas_is_creating())
                .on_click(cx.listener(|this, _, _, cx| this.create_canvas_frame(cx)))
                .into_any_element(),
            shape(
                "canvas-add-rect",
                KitIcon::Square,
                "Add rectangle",
                ShapeKind::Rect,
            ),
            shape(
                "canvas-add-ellipse",
                KitIcon::Circle,
                "Add ellipse",
                ShapeKind::Ellipse,
            ),
            shape(
                "canvas-add-text",
                KitIcon::Type,
                "Add text",
                ShapeKind::Text,
            ),
            action_icon("canvas-delete", KitIcon::Trash, "Delete layer  ⌫")
                .disabled(!can_delete)
                .on_click(cx.listener(|this, _, _, cx| this.delete_canvas_layer(cx)))
                .into_any_element(),
            dock_gap(&rush).into_any_element(),
            action_icon("canvas-zoom-out", KitIcon::Minus, "Zoom out")
                .on_click(cx.listener(|this, _, _, cx| this.step_zoom(false, cx)))
                .into_any_element(),
            dock_number(format!("{}%", (zoom * 100.0).round()), 40.0, &rush),
            action_icon("canvas-zoom-in", KitIcon::Plus, "Zoom in")
                .on_click(cx.listener(|this, _, _, cx| this.step_zoom(true, cx)))
                .into_any_element(),
            action_icon("canvas-fit", KitIcon::Scan, "Fit canvas")
                .disabled(placed.is_empty())
                .on_click(fit)
                .into_any_element(),
        ];
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rush.sunken)
            .child(viewport_probe)
            .child(board_dots(self.board.scroll.clone(), rush.border))
            .child(body)
            // Without frames the one thing to do is already in the middle of the board.
            .when(!placed.is_empty(), |board| board.child(dock(tools, &rush)))
            .into_any_element()
    }

    /// The frame's history, undo and redo, in the page's header.
    pub(super) fn canvas_actions(&self, cx: &mut Context<Self>) -> KindActions {
        if self.canvas.detail.is_none() {
            return KindActions::default();
        }
        let mut tools: Vec<_> = self.frame_history(cx).into_iter().collect();
        tools.extend([
            action_icon("canvas-undo", KitIcon::Undo2, "Undo  ⌘Z")
                .disabled(!self.canvas_can_undo(false))
                .on_click(cx.listener(|this, _, _, cx| this.canvas_undo(false, cx)))
                .into_any_element(),
            action_icon("canvas-redo", KitIcon::Redo2, "Redo  ⇧⌘Z")
                .disabled(!self.canvas_can_undo(true))
                .on_click(cx.listener(|this, _, _, cx| this.canvas_undo(true, cx)))
                .into_any_element(),
        ]);
        #[cfg(target_os = "macos")]
        let named = self.show_button(cx).into_iter().collect();
        #[cfg(not(target_os = "macos"))]
        let named = Vec::new();
        KindActions { tools, named }
    }
}

/// The board's dotted ground, which moves along with the frames.
fn board_dots(scroll: gpui::ScrollHandle, color: gpui::Hsla) -> impl IntoElement {
    const PITCH: f32 = 24.0;
    gpui::canvas(
        |_, _, _| (),
        move |area, (), window, _| {
            let offset = scroll.offset();
            let first = |moved: gpui::Pixels| f32::from(moved).rem_euclid(PITCH);
            let (left, top) = (first(offset.x), first(offset.y));
            let across = (f32::from(area.size.width) / PITCH) as usize + 1;
            let down = (f32::from(area.size.height) / PITCH) as usize + 1;
            for row in 0..down {
                for column in 0..across {
                    let at = gpui::point(
                        area.left() + px(left + column as f32 * PITCH),
                        area.top() + px(top + row as f32 * PITCH),
                    );
                    window.paint_quad(
                        gpui::fill(gpui::Bounds::new(at, gpui::size(px(2.0), px(2.0))), color)
                            .corner_radii(px(1.0)),
                    );
                }
            }
        },
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// A sidebar row: a page (the shown one on `selection`), or a frame or layer at a depth (the
/// picked one in the accent, since the team gets it as the selection).
#[derive(Clone, Copy)]
enum RowKind {
    Page,
    Layer(usize),
}

fn row(
    id: gpui::SharedString,
    icon: KitIcon,
    label: String,
    kind: RowKind,
    active: bool,
    rush: RushTheme,
) -> SmoothDiv {
    let base = div()
        .id(id)
        .pr_2()
        .flex()
        .items_center()
        .rounded(RADIUS_SM)
        .cursor_pointer();
    match kind {
        RowKind::Page => base
            .h(px(30.0))
            .pl_2()
            .gap(px(10.0))
            .type_size(TYPE_BODY)
            .bg(if active {
                rush.selection
            } else {
                gpui::transparent_black()
            })
            .text_color(rush.text)
            .smooth()
            .transition_bg()
            .when(!active, |this| this.hover_bg(rush.fill))
            .active_bg(rush.selection)
            .child(
                Icon::new(icon)
                    .size(crate::theme::ICON_MD)
                    .text_color(rush.text_muted),
            )
            .child(div().flex_1().min_w_0().truncate().child(label)),
        RowKind::Layer(depth) => base
            .h(px(28.0))
            .pl(px(8.0 + depth as f32 * 16.0))
            .gap_2()
            .type_size(TYPE_SECONDARY)
            .bg(if active {
                rush.accent_surface
            } else {
                gpui::transparent_black()
            })
            .text_color(if active {
                rush.accent_text
            } else {
                rush.text_muted
            })
            .smooth()
            .transition_bg()
            .transition_text()
            .when(!active, |this| {
                this.hover_bg(rush.fill)
                    .hover_text(rush.text)
                    .active_bg(rush.selection)
            })
            .child(
                Icon::new(icon)
                    .size(crate::theme::ICON_MD)
                    .text_color(if active { rush.accent_text } else { rush.icon }),
            )
            .child(div().flex_1().min_w_0().truncate().child(label)),
    }
}

fn layer_icon(kind: LayerKind) -> KitIcon {
    match kind {
        LayerKind::Frame => KitIcon::Hash,
        LayerKind::Group => KitIcon::Group,
        LayerKind::Text => KitIcon::Type,
        LayerKind::Image => KitIcon::Image,
        LayerKind::Shape => KitIcon::Square,
    }
}

/// The ring, its corner handles and the "W × H" badge around a frame or a layer's declared box.
fn selection(
    left: f32,
    top: f32,
    (x, y, w, h): (f32, f32, f32, f32),
    zoom: f32,
    rush: RushTheme,
) -> Vec<AnyElement> {
    let (l, t, w2, h2) = (left + x * zoom, top + y * zoom, w * zoom, h * zoom);
    vec![
        div()
            .absolute()
            .left(px(l - 1.0))
            .top(px(t - 1.0))
            .w(px(w2 + 2.0))
            .h(px(h2 + 2.0))
            .border_2()
            .border_color(rush.accent)
            .into_any_element(),
        div()
            .absolute()
            .left(px(l))
            .top(px(t + h2 + 7.0))
            .w(px(w2))
            .flex()
            .justify_center()
            .child(
                div()
                    .h(px(18.0))
                    .px_1p5()
                    .rounded(RADIUS_PILL)
                    .bg(rush.accent)
                    .type_size(TYPE_MICRO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.on_accent)
                    .whitespace_nowrap()
                    .child(format!("{} × {}", w.round(), h.round())),
            )
            .into_any_element(),
    ]
}
