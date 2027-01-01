//! A sound on its stage: its cover when it has one, the shape of the sound to move through, and
//! where it is now.

use std::{sync::Arc, time::Instant};

use gpui::{
    AnyElement, Bounds, Context, Hsla, ImageSource, InteractiveElement as _, IntoElement as _,
    MouseButton, ObjectFit, ParentElement as _, Pixels, RenderImage,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{FilePage, Shown, moment};
use crate::models::media::picture::{drawable, light};
use crate::models::media::sound::{Playing, Sound};
use crate::models::spaces::human_size;
use crate::platform::fonts::MONO_FONT_FAMILY;
use crate::theme::TypeScale as _;
use crate::theme::{
    DOCK_CLEARANCE, RADIUS_LG, RushTheme, TYPE_HEADING, TYPE_MICRO, action_icon, dock,
};

/// Seconds the arrows and the tools beside Play move by.
pub(super) const SKIP: f64 = 10.0;
const COVER: f32 = 240.0;
/// The widest the shape is drawn, and its height without and with a cover above it.
const SHAPE_WIDTH: f32 = 880.0;
const SHAPE_HEIGHT: (f32, f32) = (200.0, 120.0);

pub(super) struct SoundView {
    sound: Sound,
    cover: Option<(Arc<RenderImage>, Arc<RenderImage>)>,
    /// Where it is, while it doesn't play.
    at: f64,
    playing: Option<(Playing, Instant)>,
    /// The pointer over the shape, as a share of its length.
    hover: Option<f32>,
    /// The pointer drags the place along; it plays on from there once let go.
    dragging: bool,
    error: Option<String>,
    pub(super) ticking: bool,
    /// Where the shape was last drawn.
    shape: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
}

impl SoundView {
    pub(super) fn new(mut sound: Sound) -> Self {
        let cover = sound.cover.take().map(|cover| {
            let light = light(&cover);
            (drawable(cover), light)
        });
        Self {
            sound,
            cover,
            at: 0.0,
            playing: None,
            hover: None,
            dragging: false,
            error: None,
            ticking: false,
            shape: Default::default(),
        }
    }

    pub(super) fn images(self) -> Vec<Arc<RenderImage>> {
        self.cover
            .map(|(cover, light)| vec![cover, light])
            .unwrap_or_default()
    }

    pub(super) fn light(&self) -> Option<Arc<RenderImage>> {
        self.cover.as_ref().map(|(_, light)| light.clone())
    }

    pub(super) fn facts(&self) -> Vec<String> {
        vec![moment(self.sound.seconds), human_size(self.sound.bytes)]
    }

    pub(super) fn now(&self) -> f64 {
        let played = self
            .playing
            .as_ref()
            .filter(|_| !self.dragging)
            .map_or(0.0, |(_, since)| since.elapsed().as_secs_f64());
        (self.at + played).min(self.sound.seconds)
    }

    pub(super) fn waveform(&self) -> &[f32] {
        &self.sound.shape
    }
    pub(super) fn seconds(&self) -> f64 {
        self.sound.seconds
    }
    pub(super) fn is_playing(&self) -> bool {
        self.playing.is_some()
    }
    pub(super) fn failed(&self) -> bool {
        self.error.is_some()
    }

    pub(super) fn pause(&mut self) {
        self.at = self.now();
        self.playing = None;
    }

    pub(super) fn play(&mut self) {
        if self.at >= self.sound.seconds - 0.05 {
            self.at = 0.0;
        }
        self.error = None;
        match Playing::start(&self.sound, self.at) {
            Ok(playing) => self.playing = Some((playing, Instant::now())),
            Err(error) => self.error = Some(error),
        }
    }

    /// Goes to this moment, playing on if it was.
    pub(super) fn seek(&mut self, to: f64) {
        let plays = self.playing.take().is_some();
        self.at = to.clamp(0.0, self.sound.seconds);
        if plays {
            self.play();
        }
    }

    /// Follows the player; `false` once there is nothing left to follow.
    pub(super) fn tick(&mut self) -> bool {
        if let Some((playing, _)) = &mut self.playing {
            match playing.ended() {
                Ok(false) => {}
                Ok(true) => {
                    self.playing = None;
                    self.at = 0.0;
                }
                Err(error) => {
                    self.pause();
                    self.error = Some(error);
                }
            }
        }
        self.ticking = self.playing.is_some();
        self.ticking
    }

    /// The share of the length under this point of the window.
    fn share_at(&self, x: Pixels) -> f32 {
        let shape = self.shape.get();
        ((x - shape.left()) / shape.size.width.max(px(1.0))).clamp(0.0, 1.0)
    }
}

impl FilePage {
    pub(super) fn toggle_sound(&mut self, cx: &mut Context<Self>) -> bool {
        if let Shown::Sound(view) = &mut self.viewer.shown {
            if view.playing.is_some() {
                view.pause();
            } else {
                view.play();
            }
            self.tick_viewer(cx);
            cx.notify();
        }
        true
    }

    pub(super) fn skip_sound(&mut self, by: f64, cx: &mut Context<Self>) -> bool {
        if let Shown::Sound(view) = &mut self.viewer.shown {
            view.seek(view.now() + by);
            cx.notify();
        }
        true
    }

    pub(super) fn render_sound(
        &self,
        view: &SoundView,
        (width, height): (f32, f32),
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let playing = view.playing.is_some();
        let now = view.now();
        let shape_width = (width - 96.0).clamp(160.0, SHAPE_WIDTH);
        // The shape stays when the window is too low for the cover.
        let covered = view.cover.is_some() && height > COVER + 330.0;
        let shape_height = if covered {
            SHAPE_HEIGHT.1
        } else {
            SHAPE_HEIGHT.0
        };
        let clock = |text: String, color: Hsla| {
            div()
                .font_family(MONO_FONT_FAMILY)
                .type_size(TYPE_MICRO)
                .text_color(color)
                .child(text)
        };
        let seconds = view.sound.seconds;
        let skip = |by: f64| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.skip_sound(by, cx);
            })
        };
        let (back, on) = (skip(-SKIP), skip(SKIP));
        let (icon, label) = if playing {
            (KitIcon::Pause, "Pause  Space")
        } else {
            (KitIcon::Play, "Play  Space")
        };
        let tools = [
            action_icon("sound-back", KitIcon::RotateCcw, "Back 10 seconds  ←")
                .on_click(back)
                .into_any_element(),
            action_icon("sound-play", icon, label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_sound(cx);
                }))
                .into_any_element(),
            action_icon("sound-on", KitIcon::RotateCw, "On 10 seconds  →")
                .on_click(on)
                .into_any_element(),
        ];
        div()
            .absolute()
            .size_full()
            .child(
                v_flex()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom(DOCK_CLEARANCE)
                    .items_center()
                    .justify_center()
                    .gap(px(28.0))
                    .map(|this| match &view.cover {
                        Some((cover, _)) if covered => this.child(
                            div()
                                .size(px(COVER))
                                .rounded(RADIUS_LG)
                                .shadow(rush.shadow_float())
                                .child(
                                    img(ImageSource::Render(cover.clone()))
                                        .size_full()
                                        .rounded(RADIUS_LG)
                                        .object_fit(ObjectFit::Cover),
                                ),
                        ),
                        _ => this.child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .type_size(TYPE_HEADING)
                                .text_color(rush.text)
                                .child(moment(now)),
                        ),
                    })
                    .child(
                        v_flex()
                            .w(px(shape_width))
                            .gap_2()
                            .child(self.render_shape(view, shape_height, rush, cx))
                            .child(
                                h_flex()
                                    .justify_between()
                                    // Under a cover this is the only clock there is.
                                    .child(clock(
                                        match view.hover {
                                            Some(at) => moment(f64::from(at) * seconds),
                                            None if covered => moment(now),
                                            None => String::new(),
                                        },
                                        rush.text,
                                    ))
                                    .child(clock(moment(seconds), rush.text_muted)),
                            ),
                    )
                    .children(
                        view.error
                            .as_deref()
                            .map(|error| crate::theme::error_line(error, &rush)),
                    ),
            )
            .child(dock(tools, &rush))
            .into_any_element()
    }

    /// The sound's shape: bars around a middle line, the part already played in the accent.
    fn render_shape(
        &self,
        view: &SoundView,
        height: f32,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bars = view.sound.shape.clone();
        let played = (view.now() / view.sound.seconds.max(0.001)) as f32;
        let hover = view.hover;
        let bounds = view.shape.clone();
        let paint = gpui::canvas(
            move |area, _, _| bounds.set(area),
            move |area, (), window, _| {
                crate::theme::paint_waveform(area, &bars, played, hover, &rush, window)
            },
        )
        .size_full();
        div()
            .id("sound-shape")
            .w_full()
            .h(px(height))
            .cursor_pointer()
            .child(paint)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if let Shown::Sound(view) = &mut this.viewer.shown {
                        view.dragging = true;
                        view.at = f64::from(view.share_at(event.position.x)) * view.sound.seconds;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if let Shown::Sound(view) = &mut this.viewer.shown {
                    let share = view.share_at(event.position.x);
                    view.hover = Some(share);
                    if view.dragging {
                        view.at = f64::from(share) * view.sound.seconds;
                    }
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if let Shown::Sound(view) = &mut this.viewer.shown
                    && !over
                {
                    view.hover = None;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_sound_go(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_sound_go(cx)),
            )
            .into_any_element()
    }

    /// The pointer let go of the shape: it plays on from there.
    fn let_sound_go(&mut self, cx: &mut Context<Self>) {
        if let Shown::Sound(view) = &mut self.viewer.shown
            && std::mem::take(&mut view.dragging)
        {
            view.seek(view.at);
            cx.notify();
        }
    }
}
