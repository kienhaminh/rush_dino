//! Play the edited cut before the complete seekable preview exists. The active
//! piece and its successor each own their file until their decoder is dropped.
use super::{FilePage, VideoState, playback, spawn_api};
use gpui::Context;
use std::{
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const FIRST: u64 = 60;
const AHEAD: u64 = 180;

struct Next {
    player: playback::Player,
    // None means the complete preview, which already uses timeline frames.
    part: Option<Range<u64>>,
}

struct Request(Arc<AtomicBool>);

impl Drop for Request {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Early {
    pub(super) playing: bool,
    active: Option<Range<u64>>,
    next: Option<Next>,
    loading: Option<Request>,
    error: Option<String>,
    pub(super) waiting_for_movie: bool,
}

impl VideoState {
    pub(super) fn playing(&self) -> bool {
        self.early.playing || self.player.is_playing()
    }

    pub(super) fn playing_window(&self) -> bool {
        self.early.playing && self.early.active.is_some()
    }

    pub(super) fn player_frame(&self) -> Option<u64> {
        if let Some(part) = &self.early.active {
            Some(part.start + self.player.position())
        } else {
            self.proxy.as_ref().map(|_| self.player.position())
        }
    }

    // Keep the picture visible until its replacement arrives. Only a window
    // player has a local clock, so restore the full player before seeking.
    pub(super) fn leave_window(&mut self) {
        let active = self.early.active.is_some();
        self.early = Early::default();
        if active {
            let picture = self.player.take_picture();
            self.player.clear();
            self.player.hold(picture);
            self.frame_at = None;
            if let (Some(dir), Some(p)) = (&self.proxy, &self.project) {
                self.player.load(
                    dir.path().join("preview.mp4"),
                    p.frames(),
                    &p.aspect,
                    self.position,
                );
            }
        }
    }

    pub(super) fn pause_playback(&mut self) {
        self.early.playing = false;
        self.player.pause();
        if self.proxy.is_some() {
            self.leave_window();
        }
    }

    pub(super) fn preview_ready(&mut self, path: PathBuf) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let frames = project.frames();
        self.early.loading = None;
        self.early.next = None;
        self.early.error = None;
        if let Some(part) = &self.early.active
            && self.early.playing
            && self.player.is_playing()
        {
            // Finishing a render must not interrupt the current picture or sound.
            if part.end < frames {
                let mut player = playback::Player::default();
                player.load(path, frames, &project.aspect, part.end);
                self.early.next = Some(Next { player, part: None });
            }
            return;
        }
        let resume = self.early.playing;
        let at = if resume && self.early.active.is_some() {
            self.position.saturating_add(1).min(frames - 1)
        } else {
            self.position
        };
        self.early = Early::default();
        let picture = self.player.take_picture();
        self.player.load(path, frames, &project.aspect, at);
        self.player.hold(picture);
        if resume {
            self.player.begin();
        }
    }
}

impl FilePage {
    pub(super) fn play_early(&mut self, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let Some(project) = &v.project else { return };
        let frames = project.frames();
        if frames == 0 || v.exporting() {
            return;
        }
        if v.position + 1 >= frames {
            v.leave_window();
            v.position = 0;
        }
        v.frame_request = None;
        v.retouch.settle();
        v.early.playing = true;
        v.error = None;
        if let Some(part) = &v.early.active
            && v.position + 1 < part.end
        {
            v.player.toggle();
            self.tick_video(cx);
        } else {
            self.advance_window(cx);
        }
        cx.notify();
    }

    /// The first piece is prepared at a settled position, never once per
    /// pointer move. During playback at most one further piece is in flight.
    pub(super) fn prepare_window(&mut self, cx: &mut Context<Self>) {
        let v = &self.video;
        if v.proxy.is_some()
            || v.exporting()
            || v.dragging.is_some()
            || v.early.loading.is_some()
            || v.early.next.is_some()
        {
            return;
        }
        let Some(project) = &v.project else { return };
        let frames = project.frames();
        if frames <= super::AUTO_PREVIEW_FRAMES {
            return;
        }
        let (start, count) = v
            .early
            .active
            .as_ref()
            .map_or((v.position, FIRST), |part| (part.end, AHEAD));
        if start >= frames || (start + 1 == frames && !v.early.playing) {
            return;
        }
        let span = start..start.saturating_add(count).min(frames);
        let project = project.clone();
        let id = self.space_id.clone();
        let media = v.media.clone();
        let Some(api) = self.api(cx) else { return };
        let signal = Arc::new(AtomicBool::new(false));
        self.video.early.loading = Some(Request(signal.clone()));
        let cancel = signal.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                tokio::task::spawn_blocking(move || {
                    let dir = media.render_window(&api, &id, &project, span.clone(), &cancel)?;
                    let player =
                        playback::Player::window(dir, span.end - span.start, &project.aspect);
                    Ok::<_, String>(Next {
                        player,
                        part: Some(span),
                    })
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |this, result, cx| {
                let v = &mut this.video;
                if signal.load(Ordering::Relaxed) || this.detached_reason.is_some() {
                    return;
                }
                v.early.loading = None;
                match result {
                    Ok(next) => v.early.next = Some(next),
                    Err(error) => {
                        if !v.early.playing {
                            return;
                        }
                        v.early.error = Some(error);
                    }
                }
                if v.early.playing && !v.player.is_playing() {
                    this.advance_window(cx);
                }
            },
        );
    }

    /// Called on Play, when a piece finishes, or when a slower renderer catches up.
    pub(super) fn advance_window(&mut self, cx: &mut Context<Self>) {
        let v = &mut self.video;
        if !v.early.playing {
            return;
        }
        if v.player.error().is_some()
            || v.early
                .active
                .as_ref()
                .is_some_and(|part| v.project.as_ref().is_some_and(|p| part.end == p.frames()))
        {
            v.early.playing = false;
            if v.proxy.is_some() {
                v.leave_window();
                self.tick_video(cx);
            }
            return;
        }
        if let Some(error) = v.early.error.take() {
            // If the local piece couldn't be prepared, keep the original
            // Play request until the regular renderer finishes or is paused.
            v.early.waiting_for_movie = true;
            if v.job.is_none() {
                self.render_movie(None, cx);
            }
            self.video.error = Some(error);
            return;
        }
        let Some(next) = v.early.next.take() else {
            self.prepare_window(cx);
            return;
        };
        let first = v.early.active.is_none();
        let already_visible = first && v.frame_at == Some(v.position) && v.player.holds();
        let held = v.player.take_picture();
        v.player.clear();
        v.player.free(cx);
        v.player = next.player;
        v.player.hold(held);
        v.frame_at = None;
        v.early.active = next.part;
        v.early.playing = v.early.active.is_some();
        if already_visible {
            // Consume frame zero if it is buffered. The usual resume path
            // can then present its successor on this paint.
            v.player.tick();
            v.player.toggle();
        } else {
            v.player.begin();
        }
        self.tick_video(cx);
        self.prepare_window(cx);
        if first && self.video.job.is_none() && self.video.proxy.is_none() {
            self.render_movie(None, cx);
        }
    }
}
