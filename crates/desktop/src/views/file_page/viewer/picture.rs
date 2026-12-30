//! A picture on its stage: fitted, zoomed around the pointer, dragged, and the pictures beside
//! it in the same folder.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, ImageSource, InteractiveElement as _, IntoElement as _, MouseButton,
    ObjectFit, ParentElement as _, Pixels, Point, RenderImage, Styled as _, StyledImage as _,
    Window, checkerboard, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::Disableable as _;
use gpui_kit_assets::IconName as KitIcon;

use super::framing::{Framing, Stage};
use super::{FileKind, FilePage, Shown, Zoom, zoom_tools};
use crate::models::media::picture::Picture;
use crate::models::spaces::{human_size, parent_path};
use crate::theme::{
    DOCK_CLEARANCE, RADIUS_SM, RushTheme, action_icon, dock, dock_gap, dock_number,
};
use crate::views::file_page::{FilePlace, Leave};

/// How much a turn of the wheel zooms, per pixel it would have scrolled.
const WHEEL: f32 = 0.004;
/// The squares behind the see-through parts of a picture.
const SQUARE: f32 = 8.0;

pub(super) struct PictureView {
    picture: Picture,
    pub(super) framing: Framing,
    /// Where the pointer was when the drag last moved the picture.
    drag: Option<Point<Pixels>>,
}

impl PictureView {
    pub(super) fn new(picture: Picture, framing: Framing) -> Self {
        Self {
            picture,
            framing,
            drag: None,
        }
    }

    pub(super) fn images(self) -> [Arc<RenderImage>; 2] {
        [self.picture.image, self.picture.light]
    }

    pub(super) fn light(&self) -> Arc<RenderImage> {
        self.picture.light.clone()
    }

    pub(super) fn facts(&self) -> Vec<String> {
        vec![
            format!("{} × {}", self.picture.width, self.picture.height),
            human_size(self.picture.bytes),
        ]
    }

    fn stage(&self, size: (f32, f32)) -> Stage {
        let own = (self.picture.width as f32, self.picture.height as f32);
        Stage {
            size,
            below: f32::from(DOCK_CLEARANCE),
            picture: own,
            sharp: self.picture.image.size(0).width.0 as f32 / own.0.max(1.0),
        }
    }
}

impl FilePage {
    /// Runs `act` on the picture's framing, with the stage it is on and where that stage is.
    fn frame_picture(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Framing, &Stage, Point<Pixels>),
    ) {
        let bounds = self.viewer.stage.get();
        if let Shown::Picture(view) = &mut self.viewer.shown {
            let stage = view.stage((bounds.size.width.into(), bounds.size.height.into()));
            act(&mut view.framing, &stage, bounds.origin);
            cx.notify();
        }
    }

    pub(super) fn zoom_picture(&mut self, zoom: Zoom, cx: &mut Context<Self>) {
        self.frame_picture(cx, |framing, stage, _| match zoom {
            Zoom::In => framing.step(true, stage),
            Zoom::Out => framing.step(false, stage),
            Zoom::Fit => framing.fit(),
        });
    }

    fn zoom_picture_at(&mut self, factor: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.frame_picture(cx, |framing, stage, origin| {
            framing.zoom(factor, on_stage(at, origin), stage)
        });
    }

    /// The pictures of this one's folder in the list's order, and which one this is.
    fn neighbours(&self, cx: &gpui::App) -> Option<(Vec<String>, usize)> {
        let state = self.app_state.read(cx);
        state.plugins.view_enabled("space").then_some(())?;
        let tree = state.spaces.trees.get(&self.space_id)?.ready()?;
        let folder = parent_path(&self.path);
        let mut paths: Vec<String> = tree
            .entries
            .iter()
            .filter(|e| e.kind == FileKind::Image && parent_path(&e.path) == folder)
            .map(|e| e.path.clone())
            .collect();
        paths.sort_by_cached_key(|path| path.to_lowercase());
        let at = paths.iter().position(|path| *path == self.path)?;
        Some((paths, at))
    }

    /// Shows the picture `step` places on, in this one's place.
    pub(super) fn show_neighbour(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((paths, at)) = self.neighbours(cx) else {
            return false;
        };
        let Some(path) = at.checked_add_signed(step).and_then(|to| paths.get(to)) else {
            return false;
        };
        let from = self
            .app_state
            .read(cx)
            .file_page
            .as_ref()
            .map_or(crate::state::NavSection::Spaces, |file| file.from);
        let place = FilePlace {
            space_id: self.space_id.clone(),
            path: path.clone(),
            from,
        };
        self.leave(Leave::Open(place), window, cx);
        true
    }

    pub(super) fn render_picture(
        &self,
        view: &PictureView,
        size: (f32, f32),
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let stage = view.stage(size);
        let (x, y, w, h) = view.framing.place(&stage);
        let picture = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .when(view.framing.is_fitted(), |this| this.rounded(RADIUS_SM))
            .overflow_hidden()
            .map(|this| {
                if view.picture.see_through {
                    this.bg(rush.canvas).child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(checkerboard(rush.fill, SQUARE)),
                    )
                } else {
                    this.shadow(rush.shadow_float())
                }
            })
            .child(
                img(ImageSource::Render(view.picture.image.clone()))
                    .id("viewer-picture")
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .when(view.framing.is_fitted(), |this| this.rounded(RADIUS_SM)),
            );
        let mut tools = Vec::new();
        if let Some((paths, at)) = self.neighbours(cx).filter(|(paths, _)| paths.len() > 1) {
            let step = |by: isize| {
                cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                    this.show_neighbour(by, window, cx);
                })
            };
            let (back, on) = (step(-1), step(1));
            tools.extend([
                action_icon("viewer-previous", KitIcon::ChevronLeft, "Previous picture")
                    .disabled(at == 0)
                    .on_click(back)
                    .into_any_element(),
                dock_number(format!("{} / {}", at + 1, paths.len()), 44.0, &rush),
                action_icon("viewer-next", KitIcon::ChevronRight, "Next picture")
                    .disabled(at + 1 == paths.len())
                    .on_click(on)
                    .into_any_element(),
                dock_gap(&rush).into_any_element(),
            ]);
        }
        tools.extend(zoom_tools(
            view.framing.scale(&stage),
            view.framing.at_limit(&stage),
            view.framing.is_fitted(),
            &rush,
            cx,
        ));
        let moving = view.drag.is_some();
        div()
            .id("viewer-stage")
            .absolute()
            .size_full()
            .overflow_hidden()
            .map(|this| {
                if moving {
                    this.cursor_grabbing()
                } else if view.framing.is_fitted() {
                    this.cursor_default()
                } else {
                    this.cursor_grab()
                }
            })
            .child(picture)
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                let by = event.delta.pixel_delta(px(20.0));
                if event.modifiers.platform || event.modifiers.control {
                    let factor = (f32::from(by.y) * WHEEL).exp();
                    this.zoom_picture_at(factor, event.position, cx);
                } else {
                    let by = (f32::from(by.x), f32::from(by.y));
                    this.frame_picture(cx, |framing, stage, _| framing.pan(by, stage));
                }
            }))
            .on_pinch(cx.listener(|this, event: &gpui::PinchEvent, _, cx| {
                this.zoom_picture_at((1.0 + event.delta).max(0.2), event.position, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if event.click_count == 2 {
                        this.frame_picture(cx, |framing, stage, origin| {
                            framing.toggle(on_stage(event.position, origin), stage)
                        });
                    } else if let Shown::Picture(view) = &mut this.viewer.shown {
                        view.drag = Some(event.position);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                let Shown::Picture(view) = &mut this.viewer.shown else {
                    return;
                };
                let Some(from) = view.drag else { return };
                view.drag = event.dragging().then_some(event.position);
                let by = event.position - from;
                this.frame_picture(cx, |framing, stage, _| {
                    framing.pan((by.x.into(), by.y.into()), stage)
                });
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Shown::Picture(view) = &mut this.viewer.shown {
                        view.drag = None;
                        cx.notify();
                    }
                }),
            )
            .child(dock(tools, &rush))
            .into_any_element()
    }
}

/// A point of the window as one of the stage that starts at `origin`.
fn on_stage(at: Point<Pixels>, origin: Point<Pixels>) -> (f32, f32) {
    ((at.x - origin.x).into(), (at.y - origin.y).into())
}
