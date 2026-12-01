//! The canvas: the shown page's frames stacked at the chosen zoom, each with its name above it,
//! and the tool dock. Frames show as the images `frame_render` drew, never as live markup.

use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled, StyledImage as _, div, img,
    prelude::FluentBuilder as _, px, white, SharedString,
};
use gpui_component::{Icon, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::DesignSpaceView;
use crate::models::space_design::{FrameContent, FrameImage, MAX_FRAME_BYTES, find_layer, frame_key};
use crate::theme::{RADIUS_LG, RADIUS_SM, RADIUS_TRACK, RADIUS_XS, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY};

/// Canvas units of empty space around the frames.
const MARGIN: f32 = 60.0;

const TOOLS: [(&str, KitIcon); 6] = [
    ("Move", KitIcon::MousePointer2),
    ("Frame", KitIcon::Frame),
    ("Rectangle", KitIcon::Square),
    ("Pen", KitIcon::PenTool),
    ("Text", KitIcon::Type),
    ("Comment", KitIcon::MessageCircle),
];

impl DesignSpaceView {
    pub(crate) fn render_canvas(&mut self, main: &str, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.design;
        let zoom = page.zoom() as f32;
        let placed = page.placed();
        let selected = page.selected_frame.clone();
        let folder_error = page.detail.ready().and_then(|d| d.folder_error.clone());
        let folder = page.detail.ready().map(|d| d.file.path.clone()).unwrap_or_default();
        let layer_box = selected.as_ref().and_then(|path| {
            let frame = placed.iter().find(|p| &p.frame.path == path)?;
            let id = page.selected_layer.as_ref()?;
            let props = find_layer(&page.parsed(&frame.frame)?.layers, id)?.props.clone();
            Some(props)
        });
        let frames: Vec<_> = placed
            .iter()
            .map(|p| {
                let key = frame_key(&p.frame);
                let shown = if p.frame.bytes > MAX_FRAME_BYTES {
                    Err("Over 2 MB, not drawn".to_owned())
                } else {
                    match (page.frames.get(&key), page.images.get(&key)) {
                        (Some(FrameContent::Failed), _) => Err("This frame cannot be read".to_owned()),
                        (_, Some(FrameImage::Ready(image))) => Ok(image.clone()),
                        (_, Some(FrameImage::Failed(err))) => Err(err.clone()),
                        _ => Err("Loading…".to_owned()),
                    }
                };
                (p.clone(), shown)
            })
            .collect();

        let body = if frames.is_empty() {
            let (title, text) = match folder_error {
                Some(err) => ("Folder unavailable".to_owned(), err),
                None => ("No frames yet".to_owned(), format!("Ask {main} to draw a frame. Frames are .svg and .html files in {folder}.")),
            };
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .p_6()
                .child(div().text_size(TYPE_HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(rush.text).child(title))
                .child(div().max_w(px(420.0)).text_center().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child(text))
                .into_any_element()
        } else {
            let width = frames.iter().map(|(p, _)| p.size.width as f32).fold(0.0, f32::max) * zoom + MARGIN * 2.0;
            let height = frames.last().map_or(0.0, |(p, _)| (p.y + p.size.height) as f32 * zoom + MARGIN * 2.0 + 24.0);
            let mut children: Vec<AnyElement> = Vec::new();
            for (ix, (placed, shown)) in frames.into_iter().enumerate() {
                let is_selected = selected.as_deref() == Some(placed.frame.path.as_str());
                let left = MARGIN + placed.x as f32 * zoom;
                let top = MARGIN + 20.0 + placed.y as f32 * zoom;
                let (w, h) = (placed.size.width as f32 * zoom, placed.size.height as f32 * zoom);
                let path = placed.frame.path.clone();
                children.push(
                    div()
                        .id(ElementId::Name(format!("design-frame-label-{ix}").into()))
                        .absolute()
                        .left(px(left))
                        .top(px(top - 20.0))
                        .text_size(TYPE_MICRO)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .text_color(if is_selected { rush.accent } else { rush.text_subtle })
                        .on_click(cx.listener({
                            let path = path.clone();
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.select_frame(Some(path.clone()), cx)
                            }
                        }))
                        .child(placed.frame.name.clone())
                        .into_any_element(),
                );
                let content = match shown {
                    Ok(image) => img(image).size_full().object_fit(ObjectFit::Fill).into_any_element(),
                    Err(note) => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_3()
                        .text_center()
                        .text_size(TYPE_MICRO)
                        .text_color(gpui::hsla(0.0, 0.0, 0.45, 1.0))
                        .child(note)
                        .into_any_element(),
                };
                children.push(
                    div()
                        .id(ElementId::Name(format!("design-frame-{ix}").into()))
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
                let boxed = layer_box.as_ref().filter(|_| is_selected).and_then(|b| Some((b.x?, b.y?, b.width?, b.height?)));
                let outline = boxed.or(is_selected.then_some((0.0, 0.0, placed.size.width, placed.size.height)));
                if let Some((x, y, bw, bh)) = outline {
                    children.extend(selection(left, top, (x as f32, y as f32, bw as f32, bh as f32), zoom, rush));
                }
            }
            crate::shell::stops_window_drag(div().id("design-canvas-scroll"))
                .size_full()
                .overflow_scroll()
                .on_click(cx.listener(|this, _, _, cx| this.select_frame(None, cx)))
                .child(div().relative().w(px(width)).h(px(height)).children(children))
                .into_any_element()
        };

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rush.item)
            .child(body)
            .child(div().absolute().bottom(px(14.0)).left_0().right_0().flex().justify_center().child(toolbar(rush)))
            .into_any_element()
    }

    fn select_frame(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.app_state.update(cx, |s, cx| {
            s.space_pages.design.select_frame(path);
            cx.notify();
        });
    }
}

/// The ring, its corner handles and the "W × H" badge around a frame or a layer's declared box.
fn selection(left: f32, top: f32, (x, y, w, h): (f32, f32, f32, f32), zoom: f32, rush: RushTheme) -> Vec<AnyElement> {
    let (l, t, w2, h2) = (left + x * zoom, top + y * zoom, w * zoom, h * zoom);
    let handle = |hx: f32, hy: f32| {
        div().absolute().left(px(hx - 4.0)).top(px(hy - 4.0)).size(px(7.0)).bg(white()).border_2().border_color(rush.accent).into_any_element()
    };
    vec![
        div().absolute().left(px(l - 1.0)).top(px(t - 1.0)).w(px(w2 + 2.0)).h(px(h2 + 2.0)).border_2().border_color(rush.accent).into_any_element(),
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

/// The tool dock. Drawing is the bots' job, so only Move is live.
fn toolbar(rush: RushTheme) -> AnyElement {
    let tools = TOOLS.iter().enumerate().map(|(ix, (label, icon))| {
        let active = ix == 0;
        h_flex()
            .id(ElementId::Name(format!("design-tool-{label}").into()))
            .h(px(30.0))
            .min_w(px(30.0))
            .px(px(7.0))
            .justify_center()
            .rounded(RADIUS_TRACK)
            .when(active, |d| d.bg(rush.accent).text_color(rush.on_accent))
            .when(!active, |d| d.text_color(rush.text).opacity(0.6))
            .tooltip({
                let tip: SharedString = if active { (*label).into() } else { format!("{label} — ask Main in the chat").into() };
                move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
            })
            .child(Icon::new(*icon).size(px(16.0)))
            .into_any_element()
    });
    h_flex()
        .occlude()
        .gap_0p5()
        .p(px(5.0))
        .rounded(RADIUS_LG)
        .bg(rush.raised)
        .shadow(rush.shadow_float())
        .children(tools)
        .child(div().mx_1().h(px(18.0)).w(px(1.0)).bg(rush.border_strong))
        .child(
            h_flex()
                .p_0p5()
                .rounded(RADIUS_SM)
                .bg(rush.item)
                .child(h_flex().h(px(26.0)).min_w(px(28.0)).px_1p5().justify_center().rounded(RADIUS_SM).bg(rush.raised).text_color(rush.text).child(Icon::new(KitIcon::Pencil).size(px(16.0))))
                .child(h_flex().h(px(26.0)).min_w(px(28.0)).px_1p5().justify_center().text_color(rush.text_subtle).opacity(0.6).child(Icon::new(KitIcon::CodeXml).size(px(16.0)))),
        )
        .into_any_element()
}
