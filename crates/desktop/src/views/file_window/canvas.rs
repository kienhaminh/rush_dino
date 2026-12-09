//! A canvas (`*.canvas` bundle): pages and the picked frame's layers on the left, the page's
//! frames on the dotted board at the chosen zoom, and the zoom chip. Frames show as the images
//! `frame_render` drew, never as live markup. Drawing is the bots' job; the user picks a frame
//! or layer and asks the team about it.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img,
    prelude::FluentBuilder as _, px, white,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{FileWindow, piece_id, spawn_api};
use crate::client::ApiError;
use crate::models::canvas::{
    CanvasFrame, FrameContent, FrameImage, FrameKind, Layer, LayerKind, MAX_FRAME_BYTES,
    ZOOM_LEVELS, find_layer, frame_key, key_path, parse_frame,
};
use crate::theme::{
    RADIUS_CONTROL_SM, RADIUS_SM, RADIUS_XS, RushTheme, TYPE_BODY, TYPE_EYEBROW, TYPE_MICRO,
    TYPE_SECONDARY,
};
use gpui::Window;

/// How long one frame may take to draw before it shows as failed.
const DRAW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
/// Canvas units of empty space around the frames.
const MARGIN: f32 = 60.0;
/// Room above each frame for its name.
const LABEL_SPACE: f32 = 20.0;
const SIDEBAR_WIDTH: f32 = 220.0;

impl FileWindow {
    pub(super) fn load_canvas(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_canvas(&id, &path).await },
            |this, result, cx| {
                let canvas = &mut this.canvas;
                match result {
                    Ok(detail) => {
                        // Frames no longer listed are dropped; changed ones are read and drawn again.
                        let added = canvas.apply_detail(detail);
                        this.note_new_frames(added);
                        this.load_frames(cx);
                    }
                    // A reread that fails keeps the canvas shown.
                    Err(_) if canvas.detail.is_some() => {}
                    Err(err) => canvas.error = Some(err.message),
                }
                this.sync_composer(cx);
            },
        );
    }

    /// Reads the shown page's frames that are not read yet; frames over 2 MB are never read.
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
            spawn_api(
                &self.app_state,
                cx,
                async move {
                    let content = api
                        .space_read_file(&id, &path)
                        .await?
                        .file
                        .content
                        .unwrap_or_default();
                    let parsed = parse_frame(&content, kind);
                    Ok::<_, ApiError>((content, parsed))
                },
                move |this, result, cx| {
                    if !this.canvas.frames.contains_key(&key) {
                        return;
                    }
                    let content = match result {
                        Ok((content, parsed)) => FrameContent::Ready { content, parsed },
                        Err(_) => FrameContent::Failed,
                    };
                    this.canvas.frames.insert(key.clone(), content);
                    this.note_frame_read(&key);
                    this.draw_next(cx);
                },
            );
        }
        self.draw_next(cx);
    }

    /// Draws the shown page's next read frame that has no drawing yet, one at a time.
    fn draw_next(&mut self, cx: &mut Context<Self>) {
        let canvas = &mut self.canvas;
        if canvas.drawing {
            return;
        }
        let next = canvas.placed().into_iter().find_map(|placed| {
            let key = frame_key(&placed.frame);
            if canvas.images.contains_key(&key) {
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
        canvas.images.insert(key.clone(), FrameImage::Drawing);
        let html = match kind {
            FrameKind::Html => content,
            FrameKind::Svg => crate::frame_render::svg_page(&content, size.width, size.height),
        };
        let drawn = crate::frame_render::render_html(&html, size.width, size.height);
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
                let canvas = &mut this.canvas;
                canvas.drawing = false;
                if matches!(canvas.images.get(&key), Some(FrameImage::Drawing)) {
                    canvas.stale_images.remove(key_path(&key));
                    let image = match result {
                        Ok(png) => FrameImage::Ready(Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            png,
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
        self.load_frames(cx);
        self.sync_composer(cx);
        cx.notify();
    }

    fn select_frame(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.canvas.select_frame(path);
        self.sync_composer(cx);
        cx.notify();
    }

    fn select_layer(&mut self, path: String, layer: String, cx: &mut Context<Self>) {
        self.canvas.select_layer(&path, &layer);
        self.sync_composer(cx);
        cx.notify();
    }

    fn step_zoom(&mut self, cx: &mut Context<Self>) {
        let zoom = self.canvas.zoom();
        let next = ZOOM_LEVELS
            .iter()
            .copied()
            .find(|z| *z > zoom + 0.001)
            .unwrap_or(ZOOM_LEVELS[0]);
        self.canvas.zoom = next;
        cx.notify();
    }

    pub(super) fn render_canvas(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let placed = self.canvas.placed();
        let zoom = self.canvas.zoom() as f32;
        let cursors = self.render_cursors(
            &placed,
            (MARGIN, MARGIN + LABEL_SPACE),
            zoom,
            rush,
            window,
            cx,
        );
        h_flex()
            .size_full()
            .child(self.render_canvas_sidebar(rush, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_board(cursors, rush, cx)),
            )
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
                .text_size(TYPE_SECONDARY)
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
            let frame_active = canvas.selected_frame.as_deref() == Some(path.as_str())
                && canvas.selected_layer.is_none();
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
                    move |this, _, _, cx| this.select_frame(Some(path.clone()), cx)
                }))
                .into_any_element(),
            );
            if canvas.selected_frame.as_deref() != Some(path.as_str()) {
                continue;
            }
            if let Some(parsed) = canvas.parsed(&placed.frame) {
                let mut flat = Vec::new();
                flatten(&parsed.layers, 1, &mut flat);
                for (lx, (depth, layer)) in flat.into_iter().enumerate() {
                    let active = canvas.selected_layer.as_deref() == Some(layer.id.as_str());
                    let (path, id) = (path.clone(), layer.id.clone());
                    layer_rows.push(
                        row(
                            piece_id(&format!("canvas-layer-{fx}"), lx),
                            layer_icon(layer.kind),
                            layer.name.clone(),
                            RowKind::Layer(depth),
                            active,
                            rush,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_layer(path.clone(), id.clone(), cx)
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
            .bg(rush.chrome)
            .child(section_label("Pages"))
            .children(page_rows)
            .child(section_label("Layers"))
            .children(layer_rows)
            .into_any_element()
    }

    /// The page's frames on the dotted board, with the bots' `cursors` over them.
    fn render_board(
        &self,
        cursors: Vec<AnyElement>,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let canvas = &self.canvas;
        let zoom = canvas.zoom() as f32;
        let placed = canvas.placed();
        let selected = canvas.selected_frame.clone();
        let layer_box = selected.as_ref().and_then(|path| {
            let frame = placed.iter().find(|p| &p.frame.path == path)?;
            let id = canvas.selected_layer.as_ref()?;
            Some(
                find_layer(&canvas.parsed(&frame.frame)?.layers, id)?
                    .props
                    .clone(),
            )
        });
        let mut cursors = Some(cursors);
        let body = if placed.is_empty() {
            let text = canvas.error.clone().unwrap_or_else(|| {
                if canvas.detail.is_some() {
                    "No frames on this page yet. Ask the team to draw one.".to_owned()
                } else {
                    "Opening the canvas…".to_owned()
                }
            });
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(text)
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
                + MARGIN * 2.0
                + LABEL_SPACE
                + 4.0;
            let mut children: Vec<AnyElement> = Vec::new();
            for (ix, p) in placed.iter().enumerate() {
                let key = frame_key(&p.frame);
                let shown = if p.frame.bytes > MAX_FRAME_BYTES {
                    Err("Over 2 MB, not drawn".to_owned())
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
                        .text_size(TYPE_MICRO)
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
                    Ok(image) => img(image)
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
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(note)
                        .into_any_element(),
                };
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
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.select_frame(Some(path.clone()), cx)
                        }))
                        .child(content)
                        .into_any_element(),
                );
                let boxed = layer_box
                    .as_ref()
                    .filter(|_| is_selected)
                    .and_then(|b| Some((b.x?, b.y?, b.width?, b.height?)));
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
                }
            }
            div()
                .id("canvas-board-scroll")
                .size_full()
                .overflow_scroll()
                .on_click(cx.listener(|this, _, _, cx| this.select_frame(None, cx)))
                .child(
                    div()
                        .relative()
                        .w(px(width))
                        .h(px(height))
                        .children(children)
                        .children(cursors.take().unwrap_or_default()),
                )
                .into_any_element()
        };
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rush.item)
            .child(body)
            .child(
                div()
                    .id("canvas-zoom")
                    .absolute()
                    .top(px(10.0))
                    .right(px(10.0))
                    .h(px(22.0))
                    .px(px(7.0))
                    .flex()
                    .items_center()
                    .rounded(RADIUS_CONTROL_SM)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .cursor_pointer()
                    .text_size(TYPE_EYEBROW)
                    .text_color(rush.text_muted)
                    .on_click(cx.listener(|this, _, _, cx| this.step_zoom(cx)))
                    .child(format!("{}%", (zoom * 100.0).round())),
            )
            .into_any_element()
    }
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
) -> gpui::Stateful<gpui::Div> {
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
            .text_size(TYPE_BODY)
            .text_color(rush.text)
            .when(active, |this| this.bg(rush.selection))
            .when(!active, |this| this.hover(|s| s.bg(rush.fill)))
            .child(Icon::new(icon).size(px(14.0)).text_color(rush.text_muted))
            .child(div().flex_1().min_w_0().truncate().child(label)),
        RowKind::Layer(depth) => base
            .h(px(28.0))
            .pl(px(8.0 + depth as f32 * 16.0))
            .gap_2()
            .text_size(TYPE_SECONDARY)
            .when(active, |this| {
                this.bg(rush.accent_surface).text_color(rush.accent_text)
            })
            .when(!active, |this| {
                this.text_color(rush.text_muted)
                    .hover(|s| s.bg(rush.fill).text_color(rush.text))
            })
            .child(Icon::new(icon).size(px(13.0)).text_color(if active {
                rush.accent_text
            } else {
                rush.icon
            }))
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

/// The layer tree in list order with each layer's depth.
fn flatten<'a>(layers: &'a [Layer], depth: usize, out: &mut Vec<(usize, &'a Layer)>) {
    for layer in layers {
        out.push((depth, layer));
        flatten(&layer.children, depth + 1, out);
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
    let handle = |hx: f32, hy: f32| {
        div()
            .absolute()
            .left(px(hx - 4.0))
            .top(px(hy - 4.0))
            .size(px(7.0))
            .bg(white())
            .border_2()
            .border_color(rush.accent)
            .into_any_element()
    };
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
        handle(l, t),
        handle(l + w2, t),
        handle(l, t + h2),
        handle(l + w2, t + h2),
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
                    .rounded(RADIUS_XS)
                    .bg(rush.accent)
                    .text_size(TYPE_MICRO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.on_accent)
                    .whitespace_nowrap()
                    .child(format!("{} × {}", w.round(), h.round())),
            )
            .into_any_element(),
    ]
}
