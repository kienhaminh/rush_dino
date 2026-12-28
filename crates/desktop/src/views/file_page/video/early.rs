//! Play the edited cut before the complete seekable preview exists. The active
//! piece and its successors each own their file until their decoder is dropped.
use super::{FilePage, VideoState, playback, spawn_api};
use gpui::Context;
use std::{
    collections::VecDeque,
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const FIRST: u64 = 60;
// The second piece must be ready within FIRST, even on a cold Play.
const SECOND: u64 = 90;
const AHEAD: u64 = 180;

struct Next {
    player: playback::Player,
    // None means the complete preview, which already uses timeline frames.
    part: Option<Range<u64>>,
}

enum Piece {
    Rendering(Request),
    Ready(Box<Next>),
    Failed(String),
}

struct Request {
    span: Range<u64>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Early {
    pub(super) playing: bool,
    active: Option<Range<u64>>,
    queued: VecDeque<Piece>,
    start_preview: bool,
    pub(super) waiting_for_movie: bool,
}

impl Early {
    // Reserve positions before dispatch. A later render can finish first,
    // but it must never start playback or supply the next cut out of order.
    fn reserve(&mut self, span: Range<u64>) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        self.queued.push_back(Piece::Rendering(Request {
            span,
            cancel: cancel.clone(),
        }));
        cancel
    }

    fn complete(&mut self, signal: &Arc<AtomicBool>, result: Result<Next, String>) {
        if let Some(slot) = self
            .queued
            .iter_mut()
            .find(|slot| matches!(slot, Piece::Rendering(job) if Arc::ptr_eq(&job.cancel, signal)))
        {
            *slot = match result {
                Ok(next) => Piece::Ready(Box::new(next)),
                Err(error) => Piece::Failed(error),
            };
        }
    }

    fn ready(&mut self) -> Option<&mut Next> {
        match self.queued.front_mut()? {
            Piece::Ready(next) => Some(next),
            _ => None,
        }
    }

    // Two pending pieces cover the startup handoff and let each subsequent
    // render start one whole piece earlier. Do not speculate past a failure.
    fn next_span(&self, position: u64, frames: u64) -> Option<Range<u64>> {
        if self.queued.len() >= 2 || self.waiting_for_movie {
            return None;
        }
        let previous = match self.queued.back() {
            Some(Piece::Rendering(job)) => Some(&job.span),
            Some(Piece::Ready(queued)) => Some(queued.part.as_ref()?),
            Some(Piece::Failed(_)) => return None,
            None => self.active.as_ref(),
        };
        let (start, count) = match previous {
            None => (position, FIRST),
            Some(part) if part.end - part.start == FIRST => (part.end, SECOND),
            Some(part) => (part.end, AHEAD),
        };
        if start >= frames || (start + 1 == frames && previous.is_none() && !self.playing) {
            return None;
        }
        Some(start..start.saturating_add(count).min(frames))
    }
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
            self.has_timeline().then(|| self.player.position())
        }
    }

    // Keep the picture visible until its replacement arrives. Only a window
    // player has a local clock, so restore the full player before seeking.
    pub(super) fn leave_window(&mut self) {
        // A manual Build Preview may have completed during direct playback.
        // Adopt it on pause or seek, away from the running source clock.
        let active = self.early.active.is_some() || (self.player.direct() && self.proxy.is_some());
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

    #[cfg(target_os = "macos")]
    pub(super) fn schedule_next_window(&mut self) {
        if self.playing_window()
            && let Some(next) = self.early.ready()
        {
            next.player.follow(&self.player);
        }
    }

    pub(super) fn pause_playback(&mut self) {
        self.early.playing = false;
        self.player.pause();
        if self
            .early
            .ready()
            .is_some_and(|next| next.player.is_playing())
        {
            // Invalidate a scheduled cut. Resume will prime a fresh successor.
            self.early.queued.clear();
        }
        if let Some(position) = self.player_frame() {
            self.position = position;
        }
        if self.proxy.is_some() {
            self.leave_window();
        }
    }

    pub(super) fn preview_ready(&mut self, path: PathBuf) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let frames = project.frames();
        self.early.start_preview = false;
        if self.playing_window() && self.early.ready().is_some() {
            self.early.queued.truncate(1);
            // Keep an already prepared successor. Replacing it here would put a
            // fresh seek into the full movie on the critical path of the cut.
            return;
        }
        self.early.queued.clear();
        if let Some(part) = &self.early.active
            && self.early.playing
            && self.player.is_playing()
        {
            // Finishing a render must not interrupt the current picture or sound.
            if part.end < frames {
                let mut player = playback::Player::with_output(self.player.output.clone());
                player.load(path, frames, &project.aspect, part.end);
                self.early
                    .queued
                    .push_back(Piece::Ready(Box::new(Next { player, part: None })));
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
            self.prepare_window(cx);
            self.start_background_preview(cx);
        } else {
            self.advance_window(cx);
        }
        cx.notify();
    }

    /// Only prepare motion at a settled position. Bound speculative work
    /// even when callbacks arrive out of order or Play is pressed repeatedly.
    pub(super) fn prepare_window(&mut self, cx: &mut Context<Self>) {
        let v = &self.video;
        if v.proxy.is_some() || v.exporting() || v.dragging.is_some() {
            return;
        }
        let Some(project) = &v.project else { return };
        let frames = project.frames();
        if frames <= super::AUTO_PREVIEW_FRAMES {
            return;
        }
        while let Some(span) = self.video.early.next_span(self.video.position, frames) {
            let Some(api) = self.api(cx) else { return };
            let v = &mut self.video;
            let Some(project) = v.project.clone() else {
                return;
            };
            let id = self.space_id.clone();
            let media = v.media.clone();
            let output = v.player.output.clone();
            let signal = v.early.reserve(span.clone());
            let cancel = signal.clone();
            spawn_api(
                &self.app_state,
                cx,
                async move {
                    tokio::task::spawn_blocking(move || {
                        let (dir, media) =
                            media.render_window(&api, &id, &project, span.clone(), &cancel)?;
                        let player = playback::Player::window(
                            dir,
                            span.end - span.start,
                            &project.aspect,
                            output,
                        );
                        Ok::<_, String>((
                            Next {
                                player,
                                part: Some(span),
                            },
                            media,
                        ))
                    })
                    .await
                    .map_err(|e| e.to_string())?
                },
                move |this, result, cx| {
                    let v = &mut this.video;
                    if signal.load(Ordering::Relaxed) || this.detached_reason.is_some() {
                        return;
                    }
                    let result = result.map(|(next, media)| {
                        v.media.include_missing(media);
                        next
                    });
                    v.early.complete(&signal, result);
                    if v.early.playing && !v.player.is_playing() {
                        this.advance_window(cx);
                    } else {
                        this.start_background_preview(cx);
                    }
                },
            );
        }
    }

    fn start_background_preview(&mut self, cx: &mut Context<Self>) {
        let v = &mut self.video;
        // Give both near-term cuts a head start before competing for CPU.
        let early = &mut v.early;
        let primed = early
            .queued
            .iter()
            .all(|piece| matches!(piece, Piece::Ready(_)));
        // Even on a slow renderer, do not postpone the full preview forever.
        let rolling = early
            .active
            .as_ref()
            .is_some_and(|span| span.end - span.start == AHEAD);
        if early.start_preview && (primed || rolling) {
            v.early.start_preview = false;
            if v.job.is_none() && v.proxy.is_none() {
                self.render_movie(None, cx);
            }
        }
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
        let next = match v.early.queued.pop_front() {
            Some(Piece::Ready(next)) => *next,
            Some(Piece::Failed(error)) => {
                v.early.queued.clear();
                v.early.start_preview = false;
                // If the local piece couldn't be prepared, keep the original
                // Play request until the regular renderer finishes or is paused.
                v.early.waiting_for_movie = true;
                if v.job.is_none() {
                    self.render_movie(None, cx);
                }
                self.video.error = Some(error);
                return;
            }
            Some(loading @ Piece::Rendering(_)) => {
                v.early.queued.push_front(loading);
                return;
            }
            None => {
                self.prepare_window(cx);
                return;
            }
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
        if self.video.playing_window()
            && let Some(dir) = &self.video.proxy
        {
            self.video.preview_ready(dir.path().join("preview.mp4"));
        } else {
            self.prepare_window(cx);
        }
        if first && self.video.job.is_none() && self.video.proxy.is_none() {
            self.video.early.start_preview = true;
        }
        self.start_background_preview(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(span: Range<u64>) -> Next {
        Next {
            player: playback::Player::default(),
            part: Some(span),
        }
    }

    #[test]
    fn faster_second_piece_cannot_overtake_the_first_or_skip_a_cut() {
        let mut early = Early::default();
        assert_eq!(early.next_span(120, 9000), Some(120..180));
        let first = early.reserve(120..180);
        assert_eq!(early.next_span(120, 9000), Some(180..270));
        let second = early.reserve(180..270);
        early.complete(&second, Ok(piece(180..270)));
        assert!(early.ready().is_none());
        assert!(early.next_span(120, 9000).is_none());
        early.complete(&first, Ok(piece(120..180)));
        assert_eq!(early.ready().unwrap().part, Some(120..180));
        early.queued.pop_front();
        early.active = Some(120..180);
        assert_eq!(early.ready().unwrap().part, Some(180..270));
        assert_eq!(early.next_span(121, 9000), Some(270..450));
        assert_eq!(early.next_span(121, 271), Some(270..271));
        assert!(early.next_span(121, 270).is_none());
    }

    #[test]
    fn seeking_cancels_both_renders_and_ignores_late_completions() {
        let mut early = Early::default();
        let first = early.reserve(0..60);
        let second = early.reserve(60..150);
        early.queued.clear();
        let new = early.reserve(300..360);
        assert!(first.load(Ordering::Relaxed) && second.load(Ordering::Relaxed));
        early.complete(&first, Ok(piece(0..60)));
        early.complete(&second, Err("cancelled".into()));
        assert!(early.ready().is_none());
        early.complete(&new, Ok(piece(300..360)));
        assert_eq!(early.ready().unwrap().part, Some(300..360));
    }
}
