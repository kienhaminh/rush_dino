//! Chat playback shares the file viewer's decoders. A row owns its player only while mounted.
use std::path::PathBuf;

use super::{
    footage::{self, FootageView},
    moment,
    sound::SoundView,
};
use crate::{
    client::context_sources::source_link_id,
    models::{
        media::sound,
        spaces::{MessageLink, canonical_space_id, file_name, file_stem, message_link},
    },
    theme::{
        ActiveRushTheme as _, KeyboardStop as _, RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_MICRO,
        TYPE_SECONDARY, TypeScale as _, action_icon, playback_track, round_icon, skeleton_text,
    },
    views::{
        composer::{AttachmentCategory, attachment_category},
        file_page::playback::FPS,
        links,
    },
};
use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px, relative,
};
use gpui_component::{
    h_flex,
    slider::{SliderEvent, SliderState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

#[derive(IntoElement)]
pub(crate) struct InlineMedia {
    id: SharedString,
    name: String,
    href: String,
    video: bool,
}

// Keep a preloaded player through the transition from the entering row
// to the stationary row. Those two layouts can have different GPUI keys.
#[derive(Default)]
struct PendingPreviews(std::collections::HashMap<(gpui::WindowId, SharedString), Entity<Row>>);
impl Global for PendingPreviews {}

impl InlineMedia {
    fn key(&self) -> SharedString {
        SharedString::from(format!("{}:{}:{}", self.id, self.href, self.name))
    }

    pub(crate) fn preload(self, window: &Window, cx: &mut App) {
        let key = (window.window_handle().window_id(), self.key());
        if cx.default_global::<PendingPreviews>().0.contains_key(&key) {
            return;
        }
        let row = cx.new(|cx| Row::new(self, true, cx));
        let weak = row.downgrade();
        cx.default_global::<PendingPreviews>()
            .0
            .insert(key.clone(), row);
        // A chat switch or scrolling away may leave the row unclaimed.
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
            cx.update(|cx| {
                let rows = &mut cx.default_global::<PendingPreviews>().0;
                if rows
                    .get(&key)
                    .is_some_and(|row| row.entity_id() == weak.entity_id())
                {
                    rows.remove(&key);
                }
            });
        })
        .detach();
    }

    pub(crate) fn new(id: SharedString, name: &str, href: &str) -> Option<Self> {
        let (kind, name) = if source_link_id(href).is_some() {
            (attachment_category(name, false), name.to_owned())
        } else if let MessageLink::SpaceFile { path, .. } = message_link(href) {
            // A preloaded link and its mounted artifact must use the same title and key.
            let label = name.trim();
            let title = if label.is_empty()
                || label == path
                || label == file_name(&path)
                || label == href
            {
                file_stem(&path)
            } else {
                label
            };
            (attachment_category(&path, false), title.to_owned())
        } else {
            return None;
        };
        let video = match kind {
            AttachmentCategory::Audio => false,
            AttachmentCategory::Video => true,
            _ => return None,
        };
        Some(Self {
            id,
            name,
            href: href.into(),
            video,
        })
    }
}
impl RenderOnce for InlineMedia {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = self.key();
        window
            .use_keyed_state(key.clone(), cx, |window, cx| {
                let pending = cx
                    .default_global::<PendingPreviews>()
                    .0
                    .get(&(window.window_handle().window_id(), key))
                    .cloned();
                pending.unwrap_or_else(|| cx.new(|cx| Row::new(self, false, cx)))
            })
            .read(cx)
            .clone()
    }
}

struct Active(WeakEntity<Row>);
impl Global for Active {}

enum Media {
    PreviewPending,
    Idle,
    Loading,
    Failed,
    Video(Box<FootageView>),
    Audio(Box<SoundView>),
}

enum Decoded {
    Video(footage::Reel),
    Audio(sound::Sound),
}

// Only a freshly downloaded snapshot belongs to this row. Never delete a Space file.
struct Download(PathBuf);
impl Drop for Download {
    fn drop(&mut self) {
        let path = self.0.clone();
        let _ = std::thread::Builder::new()
            .name("discard-chat-media".into())
            .spawn(move || {
                let _ = std::fs::remove_file(&path);
                if let Some(dir) = path.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
            });
    }
}
struct Row {
    item: InlineMedia,
    media: Media,
    download: Option<Download>,
    progress: Entity<SliderState>,
    dragging: Option<f64>,
    hovered: bool,
}
impl Row {
    fn new(item: InlineMedia, preload: bool, cx: &mut Context<Self>) -> Self {
        let progress = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(1000.)
                .step(1.)
                .default_value(0.)
        });
        cx.subscribe(&progress, |this, _, event, cx| {
            match event {
                SliderEvent::Change(v) => this.dragging = Some(f64::from(v.end()) / 1000.),
                SliderEvent::Release(v) => {
                    this.dragging = None;
                    let share = f64::from(v.end()) / 1000.;
                    match &mut this.media {
                        Media::Audio(a) => a.seek(share * a.seconds()),
                        Media::Video(v) => v.player.seek((share * v.player.frames() as f64) as u64),
                        _ => {}
                    }
                }
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| this.clear(cx)).detach();
        // Let the chat finish rendering before reading its connection. Offscreen rows
        // disappear before the debounce while scrolling through a long transcript.
        cx.spawn(async move |this, cx| {
            if !preload {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(180))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                if matches!(this.media, Media::PreviewPending) {
                    this.load(true, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        Self {
            item,
            media: Media::PreviewPending,
            download: None,
            progress,
            dragging: None,
            hovered: false,
        }
    }
    fn clear(&mut self, cx: &mut App) {
        let images = match std::mem::replace(&mut self.media, Media::Idle) {
            Media::Video(v) => v.images(),
            Media::Audio(a) => a.images(),
            _ => return,
        };
        for image in images {
            cx.drop_image(image, None);
        }
        self.download = None;
    }
    fn load(&mut self, preview: bool, cx: &mut Context<Self>) {
        let Some(state) = links::link_state(cx) else {
            self.media = Media::Failed;
            return;
        };
        let Some(api) = state.read(cx).api.clone() else {
            self.media = Media::Failed;
            return;
        };
        let href = self.item.href.clone();
        let video = self.item.video;
        self.media = Media::Loading;
        let task = state.read(cx).runtime().spawn(async move {
            static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
            let _permit = if preview {
                Some(SLOTS.acquire().await.ok()?)
            } else {
                None
            };
            let (path, download) = if let Some(id) = source_link_id(&href) {
                let path = if preview {
                    api.download_source_up_to(id, 8 * 1024 * 1024)
                        .await
                        .ok()??
                } else {
                    api.download_context_source(id).await.ok()?
                };
                (path.clone(), Some(Download(path)))
            } else if let MessageLink::SpaceFile { space_id, path } = message_link(&href) {
                (
                    api.local_space_path(canonical_space_id(&space_id), &path)
                        .ok()?,
                    None,
                )
            } else {
                return None;
            };
            tokio::task::spawn_blocking(move || {
                let decoded = if video {
                    Decoded::Video(footage::read(&path, 0).ok()?)
                } else {
                    Decoded::Audio(sound::read(&path).ok()?)
                };
                Some((decoded, download))
            })
            .await
            .ok()
            .flatten()
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let active = cx
                    .try_global::<Active>()
                    .is_some_and(|a| a.0 == cx.weak_entity());
                if let Some((decoded, file)) = result {
                    this.download = file;
                    this.media = match decoded {
                        Decoded::Video(reel) => Media::Video(Box::new(FootageView::new(reel))),
                        Decoded::Audio(sound) => Media::Audio(Box::new(SoundView::new(sound))),
                    };
                    if active {
                        this.start();
                    }
                } else if preview {
                    this.media = Media::Idle;
                    if active {
                        this.load(false, cx);
                    }
                } else {
                    this.media = Media::Failed;
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn playing(&self) -> bool {
        match &self.media {
            Media::Video(v) => v.player.is_playing(),
            Media::Audio(a) => a.is_playing(),
            _ => false,
        }
    }
    fn pause(&mut self, cx: &mut Context<Self>) {
        match &mut self.media {
            Media::Video(v) => v.player.pause(),
            Media::Audio(a) => a.pause(),
            _ => {}
        }
        cx.notify();
    }
    fn start(&mut self) {
        match &mut self.media {
            Media::Video(v) => v.player.toggle(),
            Media::Audio(a) => a.play(),
            _ => {}
        }
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.playing() {
            self.pause(cx);
            return;
        }
        if let Some(active) = cx.try_global::<Active>().map(|a| a.0.clone())
            && active != cx.weak_entity()
        {
            let _ = active.update(cx, Self::pause);
        }
        let current = cx.weak_entity();
        cx.default_global::<PendingPreviews>()
            .0
            .retain(|_, row| row.entity_id() != current.entity_id());
        cx.set_global(Active(current));
        match self.media {
            Media::PreviewPending | Media::Idle | Media::Failed => self.load(false, cx),
            Media::Loading => {}
            _ => self.start(),
        }
        cx.notify();
    }
}

// Keep the controls as wide as the picture. Extra-tall clips use the same
// footprint as 9:16 with the full image contained inside it.
fn video_layout(shape: f32) -> (f32, f32) {
    let ratio = shape.max(9. / 16.);
    ((480. * ratio).min(448.), ratio)
}

impl Render for Row {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let (width, ratio) = match &self.media {
            Media::Video(v) => video_layout(v.player.shape()),
            _ if self.item.video => video_layout(16. / 9.),
            _ => (352., 1.),
        };
        let body = v_flex().w_full().max_w(px(width)).min_w_0().gap_1().py_2();
        let loading = matches!(self.media, Media::PreviewPending | Media::Loading);
        let (at, len, ticking, failed) = match &mut self.media {
            Media::Video(v) => {
                let ticking = v.tick(cx);
                (
                    v.player.position() as f64 / FPS,
                    v.player.frames() as f64 / FPS,
                    ticking,
                    v.player.error().is_some(),
                )
            }
            Media::Audio(a) => {
                let ticking = a.tick();
                (a.now(), a.seconds(), ticking, a.failed())
            }
            _ => (0., 0., false, matches!(self.media, Media::Failed)),
        };
        if ticking {
            window.request_animation_frame();
        }

        let (icon, tip) = if self.playing() {
            (KitIcon::Pause, "Pause")
        } else {
            (KitIcon::Play, "Play")
        };
        let href = self.item.href.clone();
        let open = href.clone();
        let title = div()
            .id("open")
            .keyboard_stop()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_ellipsis_middle()
            .font_weight(FontWeight::MEDIUM)
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .cursor_pointer()
            .hover(|el| el.text_color(rush.accent_text).underline())
            .focus_visible(|el| el.text_color(rush.accent_text).underline())
            .child(self.item.name.clone())
            .on_click(move |_, _, cx| links::open_message_link(&href, cx));
        let ready = len > 0. && !failed;
        let pos = if ready {
            self.dragging.unwrap_or(at / len).clamp(0., 1.)
        } else {
            0.
        };
        let clock = if ready {
            format!("{} / {}", moment(pos * len), moment(len))
        } else if failed {
            "Retry playback".into()
        } else if loading {
            "Loading…".into()
        } else if self.item.video {
            "Video".into()
        } else {
            "Audio".into()
        };
        if ready {
            let value = (pos * 1000.) as f32;
            if self.dragging.is_none() && self.progress.read(cx).value().end() != value {
                self.progress
                    .update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
        let open_file = action_icon("open-file", KitIcon::ExternalLink, "Open file")
            .on_click(move |_, _, cx| links::open_message_link(&open, cx));
        if self.item.video {
            let image = match &self.media {
                Media::Video(v) => v.player.rounded_image(RADIUS_LG),
                _ => None,
            };
            let header = h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .child(title)
                .child(open_file);
            let playing = self.playing();
            let show_track = ready
                && (playing
                    || self.hovered
                    || self.dragging.is_some()
                    || window.last_input_was_keyboard());
            // Use a consistent high-contrast surface over both light and dark footage.
            let mut overlay = RushTheme::dark();
            overlay.fill = gpui::black().opacity(0.66);
            overlay.selection = gpui::black().opacity(0.84);
            overlay.border = gpui::white().opacity(0.4);
            overlay.accent = gpui::white();
            let mut picture = div()
                .absolute()
                .inset_0()
                .size_full()
                .id("picture")
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)));
            if !playing && !loading {
                picture = picture.flex().items_center().justify_center().child(
                    round_icon("play", icon, format!("{tip} {}", self.item.name), &overlay)
                        .size(px(48.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle(cx);
                        })),
                );
            }
            let mut bar = h_flex()
                .occlude()
                .absolute()
                .bottom_2()
                .left_2()
                .items_center()
                .rounded(RADIUS_PILL)
                .bg(overlay.fill)
                .px_2()
                .py_1()
                .gap_2();
            if playing {
                bar = bar.child(
                    round_icon("pause", icon, format!("{tip} {}", self.item.name), &overlay)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                );
            }
            bar = bar.child(
                div()
                    .flex_shrink_0()
                    .type_size(TYPE_MICRO)
                    .tabular_nums()
                    .text_color(overlay.text)
                    .child(if ready && !show_track {
                        moment(len)
                    } else {
                        clock
                    }),
            );
            if show_track {
                bar = bar
                    .right_2()
                    .pr_3()
                    .child(div().flex_1().min_w_0().child(playback_track(
                        format!("Seek in {}", self.item.name),
                        &self.progress,
                        &[],
                        &overlay,
                    )));
            }
            return body.child(header).child(
                div()
                    .id("video")
                    .w_full()
                    .aspect_ratio(ratio)
                    .relative()
                    .rounded(RADIUS_LG)
                    .overflow_hidden()
                    .bg(rush.sunken)
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        this.hovered = *over;
                        cx.notify();
                    }))
                    .child(div().absolute().inset_0().size_full().children(image))
                    .child(picture)
                    .child(bar),
            );
        }
        let head = h_flex().w_full().min_w_0().gap_2().child(title).child(
            div()
                .flex_shrink_0()
                .type_size(TYPE_MICRO)
                .tabular_nums()
                .text_color(rush.text_muted)
                .child(clock),
        );
        let mut detail = v_flex().flex_1().min_w_0().gap_1().child(head);
        if ready {
            let peaks = match &self.media {
                Media::Audio(a) => a.waveform(),
                _ => &[],
            };
            detail = detail.child(playback_track(
                format!("Seek in {}", self.item.name),
                &self.progress,
                peaks,
                &rush,
            ));
        } else if loading {
            detail = detail.child(skeleton_text(
                "track",
                relative(1.),
                TYPE_SECONDARY,
                &rush,
                cx,
            ));
        }
        let controls = h_flex()
            .min_h(px(42.))
            .items_center()
            .w_full()
            .gap_2()
            .min_w_0()
            .child(
                round_icon("play", icon, format!("{tip} {}", self.item.name), &rush)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
            )
            .child(detail)
            .child(open_file);
        body.child(controls.p_3().rounded(RADIUS_LG).bg(rush.inset()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn video_preview_fits_portrait_and_landscape() {
        for (shape, width, height) in [
            (9. / 16., 270., 480.),
            (3. / 4., 360., 480.),
            (1., 448., 448.),
            (16. / 9., 448., 252.),
            (1. / 3., 270., 480.),
        ] {
            let (limit, ratio) = video_layout(shape);
            assert_eq!(limit, width);
            assert!((limit / ratio - height).abs() < 0.01);
        }
    }

    #[test]
    fn space_preload_matches_mounted_artifact() {
        let href = "rushdino://space/s1/voice/talk.wav";
        let key = |name| InlineMedia::new("row".into(), name, href).unwrap().key();
        assert_eq!(key("talk.wav"), key("talk"));
        assert_eq!(key(href), key("talk"));
        assert_ne!(key("Interview"), key("talk"));
    }

    #[test]
    fn only_play_attached_media() {
        let row =
            |name: &str, href: &str| InlineMedia::new("row".into(), name, href).map(|m| m.video);
        let source = format!("rushdino://source/{}", "a".repeat(64));
        assert_eq!(row("video.MP4", &source), Some(true));
        assert_eq!(row("sample.mp3", &source), Some(false));
        assert_eq!(
            row("Interview", "rushdino://space/s1/talk.wav"),
            Some(false)
        );
        assert_eq!(row("text.txt", &source), None);
        assert_eq!(row("clip.mp4", "rushdino://source/bad"), None);
        assert_eq!(row("clip.mp4", "https://example.org/clip.mp4"), None);
    }
}
