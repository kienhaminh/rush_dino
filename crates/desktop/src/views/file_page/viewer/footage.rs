//! A video file on its stage: the picture lights the page around it, and a strip of the film
//! under it is the way through.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use gpui::{
    AnyElement, App, Bounds, Context, ImageSource, InteractiveElement as _, IntoElement as _,
    Keystroke, MouseButton, ObjectFit, ParentElement as _, Pixels, RenderImage, Styled as _,
    StyledImage as _, div, img, px, relative,
};
use gpui_component::{Disableable as _, h_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{FilePage, Shown, moment};
use crate::models::spaces::human_size;
use crate::models::video_media::{self, Footage, strip};
use crate::theme::{
    DOCK_CLEARANCE, RADIUS_MD, RADIUS_SM, RushTheme, action_icon, dock, dock_number, error_line,
};
use crate::views::file_page::playback::{FPS, Player};

/// Frames the arrow keys move by.
const SKIP: i64 = 5 * FPS as i64;
/// Pictures along the strip.
const PICTURES: u64 = 24;
/// The widest the row of tools gets.
const DOCK_WIDTH: f32 = 860.0;
/// Clear space around the picture.
const EDGE: f32 = 32.0;

/// A video file as a background read brings it.
pub(super) struct Reel {
    file: PathBuf,
    footage: Footage,
    bytes: u64,
}

pub(super) fn read(file: &Path, bytes: u64) -> Result<Reel, String> {
    Ok(Reel {
        file: file.to_owned(),
        footage: video_media::footage(file)?,
        bytes,
    })
}

pub(super) struct FootageView {
    reel: Reel,
    pub(super) player: Player,
    film: Vec<Arc<RenderImage>>,
    /// It played before the pointer took the strip, and plays on once let go.
    dragging: Option<bool>,
    pub(super) ticking: bool,
    /// Where the strip was last drawn.
    strip: Rc<Cell<Bounds<Pixels>>>,
}

impl FootageView {
    pub(super) fn new(reel: Reel) -> Self {
        let mut player = Player::default();
        player.load_footage(reel.file.clone(), &reel.footage);
        Self {
            reel,
            player,
            film: Vec::new(),
            dragging: None,
            ticking: false,
            strip: Default::default(),
        }
    }

    pub(super) fn images(self) -> Vec<Arc<RenderImage>> {
        let mut images = self.film;
        images.extend(self.player.into_images());
        images
    }

    pub(super) fn facts(&self) -> Vec<String> {
        let Footage {
            duration_us,
            width,
            height,
        } = self.reel.footage;
        vec![
            format!("{width} × {height}"),
            moment(duration_us as f64 / 1_000_000.0),
            human_size(self.reel.bytes),
        ]
    }

    pub(super) fn tick(&mut self, cx: &mut App) -> bool {
        self.player.tick();
        self.player.free(cx);
        self.ticking = self.player.needs_tick();
        self.ticking
    }

    /// The frame under this point of the window.
    fn frame_at(&self, x: Pixels) -> u64 {
        let strip = self.strip.get();
        let share = ((x - strip.left()) / strip.size.width.max(px(1.0))).clamp(0.0, 1.0);
        (f64::from(share) * self.player.frames() as f64) as u64
    }
}

/// The film takes what the dock's other tools leave of the page.
fn film_width(page: f32) -> f32 {
    const TOOLS: f32 = 210.0;
    (page.min(DOCK_WIDTH) - 32.0 - TOOLS).max(80.0)
}

impl FilePage {
    /// Fills the strip with pictures along the video.
    pub(super) fn load_filmstrip(&mut self, cx: &mut Context<Self>) {
        let Shown::Footage(view) = &self.viewer.shown else {
            return;
        };
        let (file, length) = (view.reel.file.clone(), view.reel.footage.duration_us);
        let version = self.viewer.version.clone();
        let film = cx
            .background_executor()
            .spawn(async move { strip::pictures(&file, length, PICTURES) });
        cx.spawn(async move |this, cx| {
            let film = film.await;
            let _ = this.update(cx, |this, cx| {
                if this.viewer.version != version {
                    return;
                }
                if let (Shown::Footage(view), Ok(film)) = (&mut this.viewer.shown, film) {
                    view.film = film;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn with_player(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Player)) -> bool {
        if let Shown::Footage(view) = &mut self.viewer.shown {
            act(&mut view.player);
            self.tick_viewer(cx);
            cx.notify();
        }
        true
    }

    fn step_footage(&mut self, by: i64, cx: &mut Context<Self>) -> bool {
        self.with_player(cx, |player| {
            player.seek(player.position().saturating_add_signed(by))
        })
    }

    pub(super) fn footage_key(&mut self, keys: &Keystroke, cx: &mut Context<Self>) -> bool {
        let one = keys.modifiers.shift;
        match keys.key.as_str() {
            "space" => self.with_player(cx, Player::toggle),
            "left" => self.step_footage(if one { -1 } else { -SKIP }, cx),
            "right" => self.step_footage(if one { 1 } else { SKIP }, cx),
            _ => false,
        }
    }

    pub(super) fn render_footage(
        &self,
        view: &FootageView,
        (width, height): (f32, f32),
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let room = (
            (width - EDGE * 2.0).max(1.0),
            (height - EDGE - f32::from(DOCK_CLEARANCE)).max(1.0),
        );
        let shape = view.player.shape();
        // A small video is shown up to twice its size, then it only turns soft.
        let wide = room
            .0
            .min(room.1 * shape)
            .min(view.reel.footage.width as f32 * 2.0);
        let player = &view.player;
        let picture = div()
            .id("footage-picture")
            .w(px(wide))
            .h(px(wide / shape))
            .rounded(RADIUS_MD)
            .overflow_hidden()
            .shadow(rush.shadow_float())
            .bg(gpui::black())
            .children(player.image())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.with_player(cx, Player::toggle);
                }),
            );
        let (icon, label) = if player.is_playing() {
            (KitIcon::Pause, "Pause  Space")
        } else {
            (KitIcon::Play, "Play  Space")
        };
        let seconds = |frames: u64| frames as f64 / FPS;
        let step = |by: i64| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.step_footage(by, cx);
            })
        };
        let (back, on) = (step(-1), step(1));
        let last = player.frames().saturating_sub(1);
        let tools = [
            action_icon("footage-play", icon, label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.with_player(cx, Player::toggle);
                }))
                .into_any_element(),
            dock_number(moment(seconds(player.position())), 40.0, &rush),
            self.render_film(view, film_width(width), rush, cx),
            dock_number(moment(seconds(player.frames())), 40.0, &rush),
            action_icon("footage-back", KitIcon::ChevronLeft, "Previous frame  ⇧←")
                .disabled(player.position() == 0)
                .on_click(back)
                .into_any_element(),
            action_icon("footage-on", KitIcon::ChevronRight, "Next frame  ⇧→")
                .disabled(player.position() >= last)
                .on_click(on)
                .into_any_element(),
        ];
        div()
            .absolute()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top(px(EDGE))
                    .left_0()
                    .right_0()
                    .bottom(DOCK_CLEARANCE)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .items_center()
                    .justify_center()
                    .child(picture)
                    .children(player.error().map(|error| error_line(error, &rush))),
            )
            .child(dock(tools, &rush))
            .into_any_element()
    }

    /// The film from end to end, dimmed where it has not been yet, to click or drag along.
    fn render_film(
        &self,
        view: &FootageView,
        width: f32,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let last = view.player.frames().saturating_sub(1).max(1);
        let played = (view.player.position() as f32 / last as f32).clamp(0.0, 1.0);
        let bounds = view.strip.clone();
        div()
            .id("footage-film")
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(28.0))
            .cursor_pointer()
            .child(
                gpui::canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                h_flex()
                    .size_full()
                    .rounded(RADIUS_SM)
                    .overflow_hidden()
                    .bg(rush.fill)
                    .children(view.film.iter().map(|picture| {
                        div().flex_1().min_w_0().h_full().overflow_hidden().child(
                            img(ImageSource::Render(picture.clone()))
                                .size_full()
                                .object_fit(ObjectFit::Cover),
                        )
                    })),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .left(relative(played))
                    .rounded_r(RADIUS_SM)
                    .bg(rush.raised.opacity(0.55)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(-3.0))
                    .bottom(px(-3.0))
                    .left(relative(played))
                    .ml(px(-1.5))
                    .w(px(3.0))
                    .rounded(crate::theme::RADIUS_PILL)
                    .bg(rush.accent),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if let Shown::Footage(view) = &mut this.viewer.shown {
                        view.dragging = Some(view.player.is_playing());
                    }
                    this.drag_film(event.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                this.drag_film(event.position.x, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_film_go(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_film_go(cx)),
            )
            .into_any_element()
    }

    fn drag_film(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Shown::Footage(view) = &mut self.viewer.shown else {
            return;
        };
        if view.dragging.is_none() {
            return;
        }
        let frame = view.frame_at(x);
        self.with_player(cx, |player| {
            player.pause();
            player.seek(frame);
        });
    }

    fn let_film_go(&mut self, cx: &mut Context<Self>) {
        if let Shown::Footage(view) = &mut self.viewer.shown
            && view.dragging.take() == Some(true)
        {
            self.with_player(cx, Player::toggle);
        }
    }
}
