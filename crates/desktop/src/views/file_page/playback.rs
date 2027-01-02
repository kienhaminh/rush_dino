//! Plays a video into the page: a bounded, disposable decoder whose frames, and the light each
//! throws on the page, are made off the UI thread.
#[cfg(target_os = "macos")]
mod audio;
#[cfg(target_os = "macos")]
mod native;
mod scrub;
#[cfg(target_os = "macos")]
mod source;
#[cfg(target_os = "macos")]
mod still;

use std::{
    io::Read as _,
    path::PathBuf,
    process::{Child, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, ImageSource, IntoElement as _, ObjectFit, RenderImage, Styled as _,
    StyledImage as _, img,
};
use rushdino_video::Aspect;
use tokio::sync::{Notify, oneshot};

use crate::models::media::picture::light_of_frame;
use crate::models::video_media::{Footage, preview_size};

pub(super) const FPS: f64 = 30.0;

/// The longest side a camera's own file is decoded at: sharp in the page, light to push.
const FOOTAGE_SIDE: u32 = 960;

/// A picture of any size within [`FOOTAGE_SIDE`], in its own shape and on even sides.
fn within(width: u32, height: u32) -> (u32, u32) {
    let scale = (f64::from(FOOTAGE_SIDE) / f64::from(width.max(height).max(1))).min(1.0);
    let side = |n: u32| (((f64::from(n) * scale / 2.0).round() as u32) * 2).max(2);
    (side(width), side(height))
}

/// One decoded picture and its light.
#[derive(Clone)]
pub(super) struct Shown {
    image: Arc<RenderImage>,
    light: Arc<RenderImage>,
}

// Keep a quarter second of the small proxy ready across brief decoder stalls.
// Larger original footage and one-shot seeks keep the smaller queue.
// Dropping the receiver on seek also wakes a reader waiting on a full queue.
const LOOKAHEAD: usize = 8;
// Keep one pass of tiny previews to avoid repeated seeks (at most 8 x 640 x 640 BGRA).
const CACHE_FRAMES: u64 = 8;
type Picture = Result<Shown, String>;

enum Decode {
    Window,
    Preview { frames: u64 },
    Footage,
    Still,
}

// The native still and the playback stream race for the same slot. Both use
// the request's private channel, so a later seek can never see an old result.
struct FirstFrame {
    sent: std::sync::Once,
    pictures: mpsc::SyncSender<Picture>,
    ready: Arc<Notify>,
}

impl FirstFrame {
    fn send(&self, picture: Shown) {
        self.sent.call_once(|| {
            if self.pictures.send(Ok(picture)).is_ok() {
                self.ready.notify_one();
            }
        });
    }
}

struct Request {
    #[cfg(target_os = "macos")]
    native: Option<native::Producer>,
    #[cfg(target_os = "macos")]
    source: Option<Arc<source::Timeline>>,
    first: Option<Arc<FirstFrame>>,
    path: PathBuf,
    frame: u64,
    mode: Decode,
    dimensions: (u32, u32),
    pictures: mpsc::SyncSender<Picture>,
}

enum Sound {
    Prepare(PathBuf, u64),
    Play {
        path: PathBuf,
        frame: u64,
        since: Instant,
        failed: oneshot::Sender<String>,
    },
    Pause,
    Clear,
}

struct Worker {
    decoder: mpsc::Sender<Option<Request>>,
    sound: mpsc::Sender<Sound>,
    temporary: bool,
    ready: Arc<Notify>,
}

impl Worker {
    fn new(part: Option<tempfile::TempDir>) -> Self {
        Self::start(
            part,
            #[cfg(target_os = "macos")]
            None,
        )
    }

    fn start(
        part: Option<tempfile::TempDir>,
        #[cfg(target_os = "macos")] timeline: Option<Arc<source::Timeline>>,
    ) -> Self {
        let (decoder, requests) = mpsc::channel();
        let (sound, commands) = mpsc::channel();
        let ready = Arc::new(Notify::new());
        // A short preview belongs to both readers. Retire its files on
        // the last worker to exit, never on the UI thread at a cut.
        let temporary = part.is_some();
        let audio = part.map(Arc::new);
        let video = audio.clone();
        let signal = ready.clone();
        thread::spawn(move || {
            run_decoder(requests, signal);
            drop(video);
        });
        let signal = ready.clone();
        thread::spawn(move || {
            #[cfg(target_os = "macos")]
            if let Some(timeline) = timeline {
                return source::run_audio(timeline, commands, signal);
            }
            run_sound(commands, signal);
            drop(audio);
        });
        Self {
            temporary,
            decoder,
            sound,
            ready,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.ready.notify_one();
    }
}

/// A fixed origin prevents time spent decoding and painting from accumulating as drift.
#[derive(Clone, Copy)]
struct Clock {
    start: Instant,
    first: u64,
}

impl Clock {
    fn deadline(&self, frame: u64) -> Instant {
        self.start + Duration::from_secs_f64(frame.saturating_sub(self.first) as f64 / FPS)
    }

    fn wait(&self, frame: u64) -> Option<Duration> {
        self.deadline(frame).checked_duration_since(Instant::now())
    }
}

#[derive(Default, Clone)]
pub(super) struct Output {
    pub(super) pressure: crate::models::video_media::PlaybackPressure,
    #[cfg(target_os = "macos")]
    display: Option<native::Display>,
}

#[derive(Default)]
pub(super) struct Player {
    pub(super) output: Output,
    #[cfg(target_os = "macos")]
    native: Option<native::Stream>,
    #[cfg(target_os = "macos")]
    source_visible: bool,
    #[cfg(target_os = "macos")]
    source_light: Option<Arc<RenderImage>>,
    #[cfg(target_os = "macos")]
    source: Option<Arc<source::Timeline>>,
    /// Pictures the page no longer shows, still held by the graphics memory.
    spent: Vec<Arc<RenderImage>>,
    worker: Option<Worker>,
    path: Option<PathBuf>,
    frames: u64,
    dimensions: (u32, u32),
    position: u64,
    playing: bool,
    preview: bool,
    scrub: Option<scrub::Scrub>,
    pictures: Option<mpsc::Receiver<Picture>>,
    sound_error: Option<oneshot::Receiver<String>>,
    clock: Option<Clock>,
    pending: bool,
    /// Where a drag went on to while the last picture was still being decoded.
    next: Option<u64>,
    shown: Option<Shown>,
    /// On screen in place of the last picture until the next one is decoded.
    held: Option<Shown>,
    error: Option<String>,
}

impl Player {
    pub(super) fn with_output(output: Output) -> Self {
        Self {
            output,
            ..Self::default()
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn attach(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> Option<gpui::NativeView> {
        let (display, view) = native::Display::new(window, cx)?;
        self.output.display = Some(display);
        Some(view)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn presenting(&self) -> bool {
        !self.holds()
            && (self.source_visible
                || self.playing && self.native.as_ref().is_some_and(|s| s.position().is_some()))
    }

    #[cfg(target_os = "macos")]
    pub(super) fn playhead_clock(&self) -> Option<(u64, f64)> {
        self.native.as_ref()?.playhead_clock()
    }

    pub(super) fn waiting_for_source(&self) -> bool {
        self.pending && self.direct()
    }

    // GPUI's offscreen capture reads only the scene, excluding AppKit subviews.
    // Mirror the native scheduler's current frame for that renderer alone.
    #[cfg(target_os = "macos")]
    pub(super) fn capture_frame(&mut self) {
        if self.presenting()
            && !self.pending
            && let Some(still) = self
                .native
                .as_ref()
                .and_then(|s| s.snapshot(self.dimensions))
        {
            self.replace(Some(still));
        }
    }

    pub(super) fn direct(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.source.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn supports_sources(&self, project: &rushdino_video::Project) -> bool {
        self.output.display.is_some() && source::Timeline::supports(project)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn from_sources(
        project: &rushdino_video::Project,
        paths: &std::collections::HashMap<String, PathBuf>,
        at: u64,
        output: Output,
    ) -> Option<Self> {
        let timeline = Arc::new(source::Timeline::new(project, paths)?);
        let mut player = Self {
            path: Some(paths.get(&project.clips.first()?.path)?.clone()),
            dimensions: preview_size(&project.aspect),
            preview: true,
            frames: project.frames(),
            position: at,
            worker: Some(Worker::start(None, Some(timeline.clone()))),
            source: Some(timeline),
            output,
            ..Self::default()
        };
        player.request();
        Some(player)
    }

    /// A project's preview, rendered to one of its three shapes.
    pub(super) fn load(&mut self, path: PathBuf, frames: u64, aspect: &Aspect, at: u64) {
        self.show(path, frames, preview_size(aspect), true, at);
        self.prepare_scrub();
    }

    /// A temporary playback window is only ever read from beginning to end.
    /// Do not start a thumbnail pass or a native still generator for it.
    pub(super) fn window(
        dir: tempfile::TempDir,
        frames: u64,
        aspect: &Aspect,
        output: Output,
    ) -> Self {
        let mut player = Self {
            output,
            path: Some(dir.path().join("part.mp4")),
            worker: Some(Worker::new(Some(dir))),
            dimensions: preview_size(aspect),
            frames,
            preview: true,
            ..Self::default()
        };
        player.request();
        player
    }

    /// Start a preloaded decoder on its first queued frame, even for a one-frame tail.
    pub(super) fn begin(&mut self) {
        debug_assert!(self.pending);
        self.playing = true;
    }

    /// Any video file, in its own shape.
    pub(super) fn load_footage(&mut self, path: PathBuf, footage: &Footage) {
        let frames = (footage.duration_us as f64 * FPS / 1_000_000.0).floor() as u64;
        self.show(
            path,
            frames.max(1),
            within(footage.width, footage.height),
            false,
            0,
        );
    }

    fn show(&mut self, path: PathBuf, frames: u64, dimensions: (u32, u32), preview: bool, at: u64) {
        self.clear();
        self.preview = preview;
        self.path = Some(path);
        self.frames = frames;
        self.dimensions = dimensions;
        if frames > 0 {
            // A build can finish after the user has already moved to a cut.
            // Never start a second decoder or flash frame zero on the way.
            self.position = at.min(frames - 1);
            self.request();
        }
    }

    pub(super) fn stop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.native = None;
            self.source_visible = false;
            self.spent.extend(self.source_light.take());
        }
        self.scrub = None;
        self.pictures = None;
        self.sound_error = None;
        self.clock = None;
        if let Some(worker) = &self.worker {
            let _ = worker.decoder.send(None);
            let _ = worker.sound.send(Sound::Clear);
            worker.ready.notify_one();
        }
        self.playing = false;
        self.pending = false;
        self.next = None;
    }

    pub(super) fn clear(&mut self) {
        self.stop();
        if self.direct() || self.worker.as_ref().is_some_and(|worker| worker.temporary) {
            self.worker = None;
        }
        #[cfg(target_os = "macos")]
        {
            self.source = None;
        }
        self.path = None;
        self.frames = 0;
        self.position = 0;
        self.replace(None);
        self.error = None;
    }

    fn replace(&mut self, next: Option<Shown>) {
        if let Some(old) = std::mem::replace(&mut self.shown, next) {
            self.spent.extend([old.image, old.light]);
        }
    }

    /// Shows a picture made elsewhere. It stays through [`Player::clear`] and a new video, up to
    /// the first picture decoded after it.
    pub(super) fn hold(&mut self, picture: Option<Shown>) {
        if let Some(old) = std::mem::replace(&mut self.held, picture) {
            self.spent.extend([old.image, old.light]);
        }
    }

    pub(super) fn holds(&self) -> bool {
        self.held.is_some()
    }

    /// Takes the picture on screen, to hold it over a change that clears the player.
    pub(super) fn take_picture(&mut self) -> Option<Shown> {
        let picture = self.held.take().or_else(|| self.shown.take());
        #[cfg(target_os = "macos")]
        if picture.is_none() && self.source_visible {
            return self.native.as_ref()?.snapshot(self.dimensions);
        }
        picture
    }

    /// The last picture decoded, once the player rests on it.
    #[cfg(test)]
    pub(super) fn settled(&self) -> Option<Arc<RenderImage>> {
        if self.needs_tick() {
            return None;
        }
        #[cfg(target_os = "macos")]
        if self.source_visible {
            return Some(self.native.as_ref()?.snapshot(self.dimensions)?.image);
        }
        let shown = self.shown.as_ref()?;
        Some(shown.image.clone())
    }

    /// Every picture still held, for the page to let go of.
    pub(super) fn into_images(mut self) -> Vec<Arc<RenderImage>> {
        self.hold(None);
        self.replace(None);
        self.spent
    }

    /// Lets go of the pictures already played, or they stay in the graphics memory for good.
    pub(super) fn free(&mut self, cx: &mut App) {
        for image in self.spent.drain(..) {
            cx.drop_image(image, None);
        }
    }

    pub(super) fn toggle(&mut self) {
        if self.path.is_none() || self.frames == 0 {
            return;
        }
        if self.playing {
            self.pause();
            return;
        }
        self.playing = true;
        if self.position >= self.frames.saturating_sub(1) {
            self.position = 0;
            if self.preview && !self.pending && self.pictures.is_some() {
                #[cfg(target_os = "macos")]
                if self.native.is_some() {
                    self.start_clock(0, true);
                    return;
                }
                // At the end, the paused preview has frame zero buffered for replay.
                self.pending = true;
                self.tick();
            } else {
                self.request();
            }
        } else if !self.preview || self.next.is_some() || self.pictures.is_none() {
            self.request();
        } else if !self.pending {
            // A fresh source queue still contains the seek target. Start with
            // its primed audio, including the first 33 ms of the clip. After
            // a pause the scheduler has consumed that picture, so resume on
            // its successor instead.
            let first = self.position + 1;
            #[cfg(target_os = "macos")]
            let first =
                if self.direct() && self.native.as_ref().is_some_and(|s| s.position().is_none()) {
                    self.position
                } else {
                    first
                };
            self.start_clock(first, false);
            self.tick();
        }
    }

    // Schedule both tracks before the cut. GPUI can adopt the already playing
    // successor on its next tick, even if layout ran across the boundary.
    #[cfg(target_os = "macos")]
    pub(super) fn follow(&mut self, previous: &Self) {
        let Some(clock) = previous.clock else { return };
        if self.playing
            || previous.native.is_none()
            || !self.native.as_ref().is_some_and(native::Stream::buffered)
        {
            return;
        }
        let cut = clock.deadline(previous.frames);
        if cut.saturating_duration_since(Instant::now()) <= Duration::from_millis(1200) {
            self.playing = true;
            self.schedule(self.position, cut, false);
        }
    }

    fn start_clock(&mut self, first: u64, replay: bool) {
        self.schedule(first, Instant::now(), replay);
    }

    fn schedule(&mut self, first: u64, start: Instant, _replay: bool) {
        let (Some(worker), Some(path)) = (&self.worker, &self.path) else {
            return;
        };
        let clock = Clock { start, first };
        self.clock = Some(clock);
        #[cfg(target_os = "macos")]
        if let Some(stream) = &mut self.native {
            stream.play(clock, _replay);
        }
        let (failed, errors) = oneshot::channel();
        self.sound_error = Some(errors);
        let _ = worker.sound.send(Sound::Play {
            path: path.clone(),
            frame: if self.direct() { first } else { self.position },
            since: start,
            failed,
        });
    }

    pub(super) fn pause(&mut self) {
        if !self.playing {
            return;
        }
        self.clock = None;
        self.playing = false;
        self.sound_error = None;
        if let Some(worker) = &self.worker {
            let _ = worker.sound.send(Sound::Pause);
            worker.ready.notify_one();
        }
        #[cfg(target_os = "macos")]
        if self.direct() {
            if !self.pending
                && let Some(position) = self.native.as_mut().and_then(native::Stream::park)
            {
                self.position = position;
            }
        } else if let Some((position, still)) =
            self.native.as_ref().and_then(|s| s.pause(self.dimensions))
        {
            self.position = position;
            self.replace(Some(still));
        }
        if self.preview {
            self.prepare_replay_audio();
        } else if self.pending {
            self.request();
        } else {
            self.stop();
        }
    }

    // The video queue already wraps to frame zero. Rewind audio only
    // after the last picture has finished playing, or when paused on it.
    fn prepare_replay_audio(&self) {
        if !self.pending
            && self.position + 1 == self.frames
            && let (Some(worker), Some(path)) = (&self.worker, &self.path)
            && !worker.temporary
        {
            let _ = worker.sound.send(Sound::Prepare(path.clone(), 0));
        }
    }

    fn prepare_scrub(&mut self) {
        if self.preview
            && !self.direct()
            && self.frames > 0
            && self.scrub.is_none()
            && let Some(path) = &self.path
        {
            self.scrub = Some(scrub::Scrub::new(
                path.clone(),
                self.frames,
                self.dimensions,
            ));
        }
    }

    /// While dragging, use an already decoded picture. On release the editor calls
    /// seek once to restore the full picture and prime playback at the exact frame.
    pub(super) fn scrub(&mut self, frame: u64) {
        self.prepare_scrub();
        #[cfg(target_os = "macos")]
        if let Some(stills) = self.scrub.as_ref().and_then(|cache| cache.stills.as_ref()) {
            stills.prepare(frame);
        }
        let Some(picture) = self.scrub.as_ref().and_then(|cache| cache.get(frame)) else {
            self.seek(frame);
            return;
        };
        #[cfg(target_os = "macos")]
        {
            self.native = None;
        }
        // An older, in-flight seek must never overwrite a more recent drag.
        if self.pictures.take().is_some()
            && let Some(worker) = &self.worker
        {
            let _ = worker.decoder.send(None);
            worker.ready.notify_one();
        }
        self.pending = false;
        self.next = None;
        self.position = frame.min(self.frames.saturating_sub(1));
        self.error = None;
        self.hold(None);
        // Adjacent positions can share a sample on long timelines. Keep its GPU texture.
        if self
            .shown
            .as_ref()
            .is_none_or(|current| !Arc::ptr_eq(&current.image, &picture.image))
        {
            self.replace(Some(picture));
        }
    }

    pub(super) fn seek(&mut self, frame: u64) {
        if self.path.is_none() || self.frames == 0 {
            return;
        }
        let frame = frame.min(self.frames - 1);
        // A click can release before its uncached mouse-down seek has finished.
        if self.pending && !self.playing && self.position == frame {
            return;
        }
        self.position = frame;
        // One picture at a time: a drag that restarted the decoder at every step would show none.
        if self.pending && !self.playing {
            self.next = Some(self.position);
        } else {
            self.request();
        }
    }

    fn request(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.clock = None;
        self.sound_error = None;
        self.pending = true;
        self.next = None;
        self.error = None;
        let frame = self.position;
        let worker = self.worker.get_or_insert_with(|| Worker::new(None));
        let depth = if self.preview { LOOKAHEAD } else { 2 };
        let (pictures, frames) = mpsc::sync_channel(depth);
        self.pictures = Some(frames);
        let _ = worker.sound.send(if self.preview {
            Sound::Prepare(path.clone(), frame)
        } else {
            Sound::Clear
        });
        #[cfg(target_os = "macos")]
        let first = self
            .scrub
            .as_ref()
            .and_then(|cache| cache.stills.as_ref())
            .map(|stills| {
                let first = Arc::new(FirstFrame {
                    sent: std::sync::Once::new(),
                    pictures: pictures.clone(),
                    ready: worker.ready.clone(),
                });
                stills.deliver(frame, first.clone());
                first
            });
        #[cfg(not(target_os = "macos"))]
        let first = None;
        #[cfg(target_os = "macos")]
        let native = {
            self.native = None;
            self.output
                .display
                .clone()
                .filter(|_| self.preview)
                .map(|display| {
                    let (stream, producer) = native::Stream::new(
                        display,
                        self.frames,
                        self.output.pressure.clone(),
                        worker.ready.clone(),
                    );
                    self.native = Some(stream);
                    producer
                })
        };
        let _ = worker.decoder.send(Some(Request {
            #[cfg(target_os = "macos")]
            native,
            #[cfg(target_os = "macos")]
            source: self.source.clone(),
            first,
            path,
            frame,
            mode: if worker.temporary {
                Decode::Window
            } else if self.preview {
                Decode::Preview {
                    frames: self.frames,
                }
            } else if self.playing {
                Decode::Footage
            } else {
                Decode::Still
            },
            dimensions: self.dimensions,
            pictures,
        }));
    }

    pub(super) fn frame_ready(&self) -> Option<Arc<Notify>> {
        self.worker.as_ref().map(|w| w.ready.clone())
    }

    /// Sleep until the next presentation deadline, or wait for the decoder when it's behind.
    pub(super) fn tick(&mut self) -> Option<Duration> {
        if let Some(error) = self.sound_error.as_mut().and_then(|rx| rx.try_recv().ok()) {
            self.error = Some(error);
            self.stop();
            return None;
        }
        let mut advanced = false;
        while self.needs_tick() {
            #[cfg(target_os = "macos")]
            if let Some(stream) = &self.native {
                if stream.failed() {
                    if self.direct() {
                        // Never play a raw file as if it were an edited proxy.
                        self.error = Some("Source playback unavailable".into());
                        self.stop();
                        return None;
                    }
                    // Restart at the last visible picture using the portable player.
                    log::warn!("Native video presentation unavailable, switching to FFmpeg");
                    self.output.display = None;
                    self.request();
                    return None;
                }
                if self.waiting_for_source() {
                    if !stream.buffered() {
                        return None;
                    }
                    self.pending = false;
                    if let Some(next) = self.next.take() {
                        self.position = next;
                        self.request();
                        return None;
                    }
                    self.replace(None);
                    self.hold(None);
                    self.source_visible = true;
                    if self.playing {
                        self.start_clock(self.position, false);
                    } else {
                        self.native.as_mut()?.park();
                        self.prepare_replay_audio();
                    }
                    continue;
                }
                if !self.pending {
                    if let Some((position, light)) = stream.sample() {
                        self.position = position;
                        if self.source_visible {
                            if let Some(light) = light
                                && self
                                    .source_light
                                    .as_ref()
                                    .is_none_or(|old| !Arc::ptr_eq(old, &light))
                            {
                                self.spent.extend(self.source_light.replace(light));
                            }
                        } else if let (Some(shown), Some(light)) = (&mut self.shown, light)
                            && !Arc::ptr_eq(&shown.light, &light)
                        {
                            self.spent.push(std::mem::replace(&mut shown.light, light));
                        }
                    }
                    let clock = self.clock.as_ref()?;
                    if self.position + 1 == self.frames && clock.wait(self.frames).is_none() {
                        self.pause();
                        return None;
                    }
                    // This timer only samples the transport for GPUI. The video and
                    // audio never wait for the window to redraw.
                    return Some(
                        clock
                            .wait(self.position + 1)
                            .unwrap_or(Duration::from_millis(8)),
                    );
                }
            }
            let frame = if self.pending {
                self.position
            } else {
                self.position + 1
            };
            if let Some(wait) = self.clock.as_ref().and_then(|clock| clock.wait(frame)) {
                return Some(wait);
            }
            if frame >= self.frames {
                self.pause();
                return None;
            }
            let shown = match self.pictures.as_ref()?.try_recv() {
                Ok(Ok(picture)) => picture,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.pending {
                        self.error = Some("Could not decode a video frame".into());
                    }
                    self.stop();
                    return None;
                }
                Ok(Err(error)) => {
                    self.error = Some(error);
                    self.stop();
                    return None;
                }
            };
            if advanced {
                // Catch up to the audio clock in this paint. Intervening pictures
                // never reached the atlas, so don't evict them on every window.
                self.shown = Some(shown);
            } else {
                self.replace(Some(shown));
                self.hold(None);
                advanced = true;
            }
            self.pending = false;
            if let Some(next) = self.next.take() {
                self.position = next;
                self.request();
                return None;
            }
            self.position = frame;
            if self.playing && self.clock.is_none() {
                self.start_clock(frame, false);
            } else if self.preview && !self.playing {
                self.prepare_replay_audio();
            }
        }
        None
    }

    pub(super) fn picture_id(&self) -> Option<gpui::ImageId> {
        #[cfg(target_os = "macos")]
        if self.presenting() {
            return None;
        }
        self.on_screen().map(|picture| picture.image.id)
    }

    pub(super) fn position(&self) -> u64 {
        self.position
    }
    pub(super) fn is_playing(&self) -> bool {
        self.playing
    }
    pub(super) fn needs_tick(&self) -> bool {
        self.playing || self.pending
    }
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub(super) fn frames(&self) -> u64 {
        self.frames
    }
    /// The picture now, filling the box it is put in.
    pub(super) fn image(&self) -> Option<AnyElement> {
        self.rounded_image(gpui::px(0.))
    }
    pub(super) fn rounded_image(&self, radius: gpui::Pixels) -> Option<AnyElement> {
        self.on_screen().map(|shown| {
            img(ImageSource::Render(shown.image.clone()))
                .rounded(radius)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        })
    }
    /// Width over height of the picture.
    pub(super) fn shape(&self) -> f32 {
        self.dimensions.0.max(1) as f32 / self.dimensions.1.max(1) as f32
    }
    pub(super) fn light(&self) -> Option<Arc<RenderImage>> {
        #[cfg(target_os = "macos")]
        if self.source_visible && !self.holds() {
            return self.source_light.clone();
        }
        self.on_screen().map(|shown| shown.light.clone())
    }
    fn on_screen(&self) -> Option<&Shown> {
        self.held.as_ref().or(self.shown.as_ref())
    }
}

/// Decoded bytes, already blue first, as a picture and its light.
pub(super) fn shown((width, height): (u32, u32), bytes: Vec<u8>) -> Option<Shown> {
    let picture =
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(width, height, bytes)?);
    Some(Shown {
        light: light_of_frame(&picture),
        image: Arc::new(RenderImage::new([image::Frame::new(picture.into_rgba8())])),
    })
}

fn stop(child: &mut Option<Child>) {
    if let Some(mut child) = child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub(super) fn trace(event: &str, frame: u64, direct: bool) {
    #[cfg(target_os = "macos")]
    native::trace(event, frame, direct.into());
    #[cfg(not(target_os = "macos"))]
    let _ = (event, frame, direct);
}

fn run_decoder(receiver: mpsc::Receiver<Option<Request>>, ready: Arc<Notify>) {
    let mut decoder = None;
    let mut reader: Option<thread::JoinHandle<()>> = None;
    while let Ok(mut request) = receiver.recv() {
        stop(&mut decoder);
        if let Some(reader) = reader.take() {
            let _ = reader.join();
        }
        // During a drag the old receiver is dropped before the next request
        // is sent. Only the latest request needs to start a decoder.
        while let Ok(newer) = receiver.try_recv() {
            request = newer;
        }
        let Some(request) = request else { continue };
        #[cfg(target_os = "macos")]
        let request = {
            let mut request = request;
            if let Some(producer) = request.native.take() {
                producer.decode(&request);
                continue;
            }
            request
        };
        let (width, height) = request.dimensions;
        let mut command = crate::models::video_media::tool("ffmpeg");
        // -re throttles even the packets discarded before -ss. Pace presentation
        // in Player and let the bounded pipe put backpressure on the decoder.
        command.args(["-v", "error", "-nostdin"]);
        // Read ahead across the end of the editor's frame-verified preview.
        // Player still stops on the last picture until the user presses Play.
        let cached = match request.mode {
            Decode::Preview { frames } if frames <= CACHE_FRAMES => true,
            Decode::Window | Decode::Preview { .. } => {
                if !matches!(request.mode, Decode::Window) {
                    command.args(["-noaccurate_seek", "-stream_loop", "-1"]);
                }
                // Avoid filling a many-core decode pipeline across the loop just
                // to return the last frame. Two threads suffice for a 640px proxy.
                command.args(["-threads", "2", "-filter_threads", "1"]);
                false
            }
            _ => false,
        };
        let start = if cached { 0 } else { request.frame };
        command
            .args(["-ss", &format!("{:.6}", start as f64 / FPS), "-i"])
            .arg(&request.path)
            .args(["-map", "0:v:0", "-pix_fmt", "bgra"]);
        let scale = format!("scale={width}:{height},setsar=1");
        match request.mode {
            Decode::Preview { frames } => {
                // FFmpeg's automatic input trim can also trim the beginning of
                // every replay after a late seek. Discard only the initial keyframe
                // preroll, then number every picture across the loop continuously.
                let filter = if start == 0 {
                    scale
                } else {
                    format!(
                        "select='gte(t,-0.5/{FPS})+gt(selected_n,0)',setpts=N/({FPS}*TB),{scale}"
                    )
                };
                command.args(["-vf", &filter, "-fps_mode", "passthrough", "-threads", "1"]);
                if cached {
                    command.args(["-frames:v", &frames.to_string()]);
                }
            }
            Decode::Window => {
                command.args(["-vf", &scale, "-fps_mode", "passthrough", "-threads", "1"]);
            }
            Decode::Footage | Decode::Still => {
                command.args(["-vf", &format!("fps={FPS},{scale}")]);
                if matches!(request.mode, Decode::Still) {
                    command.args(["-frames:v", "1"]);
                }
            }
        }
        let child = command
            .args(["-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(mut child) => {
                let mut stdout = child.stdout.take().expect("piped decoder output");
                let signal = ready.clone();
                reader = Some(thread::spawn(move || {
                    let mut cache = Vec::new();
                    let mut skip = request.frame - start;
                    let mut first = request.first;
                    let send = |picture| {
                        request
                            .pictures
                            .send(Ok(picture))
                            .map(|_| signal.notify_one())
                    };
                    loop {
                        let mut bytes = vec![0; width as usize * height as usize * 4];
                        if stdout.read_exact(&mut bytes).is_err() {
                            break;
                        }
                        let Some(picture) = shown(request.dimensions, bytes) else {
                            break;
                        };
                        if cached {
                            cache.push(picture.clone());
                        }
                        if skip > 0 {
                            skip -= 1;
                        } else if let Some(first) = first.take() {
                            first.send(picture);
                        } else if send(picture).is_err() {
                            return;
                        }
                    }
                    if let Decode::Preview { frames } = request.mode
                        && cache.len() as u64 == frames
                    {
                        for picture in cache.iter().cycle() {
                            if send(picture.clone()).is_err() {
                                return;
                            }
                        }
                    }
                    drop(request.pictures);
                    signal.notify_one();
                }));
                decoder = Some(child);
            }
            Err(e) => {
                let _ = request
                    .pictures
                    .send(Err(format!("Could not start video decoder: {e}")));
                ready.notify_one();
            }
        }
    }
    stop(&mut decoder);
    if let Some(reader) = reader {
        let _ = reader.join();
    }
}

fn run_sound(receiver: mpsc::Receiver<Sound>, ready: Arc<Notify>) {
    let mut child = None;
    #[cfg(target_os = "macos")]
    let mut prepared: Option<(PathBuf, audio::Prepared)> = None;
    while let Ok(command) = receiver.recv() {
        stop(&mut child);
        match command {
            Sound::Prepare(path, frame) => {
                #[cfg(target_os = "macos")]
                {
                    let time = frame as f64 / FPS;
                    if let Some((old, player)) = &mut prepared
                        && *old == path
                        && player.prepare_at(time)
                    {
                        continue;
                    }
                    prepared = audio::Prepared::new(&path, time).map(|player| (path, player));
                }
                #[cfg(not(target_os = "macos"))]
                let _ = (path, frame);
            }
            Sound::Pause => {
                #[cfg(target_os = "macos")]
                {
                    if let Some((_, player)) = &prepared {
                        player.pause();
                    }
                }
            }
            Sound::Clear => {
                #[cfg(target_os = "macos")]
                {
                    prepared = None;
                }
            }
            Sound::Play {
                path,
                frame,
                since,
                failed,
            } => {
                // A pause, seek or closed page can supersede a play queued
                // while the audio device was still opening.
                if failed.is_closed() {
                    continue;
                }
                // If the device was still opening, join the running picture.
                let late = since.elapsed().as_secs_f64();
                let seconds = frame as f64 / FPS + if late > 1.0 / FPS { late } else { 0. };
                #[cfg(target_os = "macos")]
                if let Some((source, player)) = &prepared
                    && *source == path
                    && player.play(seconds, since.saturating_duration_since(Instant::now()))
                {
                    continue;
                }
                // ffplay cannot schedule a future start. A cancelled player drops
                // its error receiver immediately, including while waiting here.
                while Instant::now() < since && !failed.is_closed() {
                    thread::sleep(Duration::from_millis(4));
                }
                if failed.is_closed() {
                    continue;
                }
                let timestamp = format!("{seconds:.6}");
                // ffplay can seek to the preceding video keyframe.
                let result = crate::models::video_media::tool("ffplay")
                    .args([
                        "-v",
                        "error",
                        "-nodisp",
                        "-autoexit",
                        "-ss",
                        &timestamp,
                        "-vn",
                        "-af",
                        &format!("atrim=start={timestamp}"),
                    ])
                    .arg(path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                match result {
                    Ok(process) => child = Some(process),
                    Err(error) => {
                        let _ = failed.send(format!("Could not start audio player: {error}"));
                        ready.notify_one();
                    }
                }
            }
        }
    }
    stop(&mut child);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    fn has_tool(name: &str) -> bool {
        crate::models::video_media::tool(name)
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok()
    }

    fn has_ffmpeg() -> bool {
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        *AVAILABLE.get_or_init(|| has_tool("ffmpeg"))
    }

    fn has_ffplay() -> bool {
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        *AVAILABLE.get_or_init(|| has_tool("ffplay"))
    }

    fn encode_mp4(args: &[&str]) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.mp4");
        let status = crate::models::video_media::tool("ffmpeg")
            .args(["-v", "error"])
            .args(args)
            .args(["-y"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::read(&path).unwrap()
    }

    fn write_fixture(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn tiny_testsrc_12f() -> &'static [u8] {
        static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
        BYTES.get_or_init(|| {
            encode_mp4(&[
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=64x36:rate=30",
                "-frames:v",
                "12",
                "-c:v",
                "mpeg4",
            ])
        })
    }

    fn tiny_testsrc_60f() -> &'static [u8] {
        static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
        BYTES.get_or_init(|| {
            encode_mp4(&[
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=64x36:rate=30:duration=2",
                "-c:v",
                "mpeg4",
            ])
        })
    }

    fn wait_for_frame(player: &mut Player) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while player.needs_tick() && Instant::now() < deadline {
            player.tick();
            thread::sleep(Duration::from_millis(2));
        }
        player.tick();
        assert!(!player.needs_tick(), "decoder timed out");
        assert!(player.error().is_none(), "{:?}", player.error());
        assert!(player.shown.is_some());
    }

    #[test]
    fn late_tick_skips_stale_frames_and_presents_latest_due_frame() {
        let (send, pictures) = mpsc::sync_channel(20);
        let mut player = Player {
            frames: 120,
            playing: true,
            preview: true,
            shown: shown((2, 2), vec![0; 16]),
            pictures: Some(pictures),
            ..Player::default()
        };
        for frame in 1..=15 {
            send.send(Ok(shown((2, 2), vec![frame; 16]).unwrap()))
                .unwrap();
        }
        // Half a second passed between two UI updates. Of these pictures
        // only the original frame ever reached the GPU.
        player.clock = Some(Clock {
            start: Instant::now() - Duration::from_millis(500),
            first: 0,
        });
        player.tick();
        assert_eq!(player.position(), 15);
        assert_eq!(
            player.shown.as_ref().unwrap().image.as_bytes(0).unwrap(),
            [15; 16]
        );
        assert_eq!(player.spent.len(), 2);
        assert!(player.is_playing());
        player.pause();
        assert_eq!(player.position(), 15);
    }

    #[test]
    fn held_frame_persists_across_clear_and_transfers_cleanly() {
        let picture = |shade| shown((2, 2), vec![shade; 16]);
        let mut player = Player::default();
        player.replace(picture(10));
        let settled = player.settled().unwrap();
        assert_eq!(settled.as_bytes(0).unwrap(), [10; 16]);
        player.hold(picture(20));
        player.clear();
        assert!(player.settled().is_none());
        assert!(player.image().is_some() && player.light().is_some());

        // The picture that was on screen, whichever it is, goes over to the next video.
        let kept = player.take_picture();
        assert!(player.image().is_none());
        player.hold(kept);
        assert!(player.holds());
        player.hold(None);
        assert!(player.image().is_none());
        // Every picture made is let go of: two of them, each with its light.
        assert_eq!(player.into_images().len(), 4);
    }

    #[test]
    fn play_resume_and_replay_use_one_decoder() {
        let (decoder, requests) = mpsc::channel();
        let (sound, commands) = mpsc::channel();
        let (send, pictures) = mpsc::sync_channel(LOOKAHEAD);
        let mut player = Player {
            worker: Some(Worker {
                temporary: false,
                decoder,
                sound,
                ready: Arc::default(),
            }),
            path: Some("preview.mp4".into()),
            frames: 150,
            position: 66,
            preview: true,
            pictures: Some(pictures),
            ..Player::default()
        };
        for frame in [67, 68] {
            send.send(Ok(shown((2, 2), vec![frame; 16]).unwrap()))
                .unwrap();
            player.toggle();
            assert_eq!(player.position(), u64::from(frame));
            assert!(requests.try_recv().is_err());
            let Sound::Play {
                frame: from,
                failed,
                ..
            } = commands.try_recv().unwrap()
            else {
                panic!("expected sound to start");
            };
            assert_eq!(from + 1, player.position());
            player.pause();
            assert!(failed.is_closed());
            assert!(matches!(commands.try_recv(), Ok(Sound::Pause)));
            assert_eq!(player.settled().unwrap().as_bytes(0).unwrap(), [frame; 16]);
        }
        // Deliver the final picture, then reach the end of its display interval.
        player.frames = player.position() + 2;
        send.send(Ok(shown((2, 2), vec![69; 16]).unwrap())).unwrap();
        // The decoder has crossed the boundary and queued frame zero.
        send.send(Ok(shown((2, 2), vec![0; 16]).unwrap())).unwrap();
        player.playing = true;
        player.clock = Some(Clock {
            start: Instant::now() - Duration::from_secs(1),
            first: 69,
        });
        player.tick();
        assert!(!player.is_playing());
        assert_eq!(player.position(), 69);
        assert_eq!(player.settled().unwrap().as_bytes(0).unwrap(), [69; 16]);
        assert!(requests.try_recv().is_err(), "Replay restarted the decoder");
        assert!(matches!(commands.try_recv(), Ok(Sound::Pause)));
        assert!(matches!(commands.try_recv(), Ok(Sound::Prepare(_, 0))));
        player.toggle();
        assert!(player.is_playing());
        assert_eq!(player.position(), 0);
        assert!(matches!(
            commands.try_recv(),
            Ok(Sound::Play { frame: 0, .. })
        ));
        assert_eq!(
            player.shown.as_ref().unwrap().image.as_bytes(0).unwrap(),
            [0; 16]
        );
        assert!(requests.try_recv().is_err());
        player.clear();
        assert!(send.send(Err("old stream".into())).is_err());
    }

    #[test]
    fn temporary_decoder_releases_its_files_after_both_readers_exit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        let worker = Worker::new(Some(dir));
        let audio = worker.sound.clone();
        let video = worker.decoder.clone();
        drop(worker);
        drop(video);
        assert!(path.exists());
        drop(audio);
        let deadline = Instant::now() + Duration::from_secs(5);
        while path.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn playing_from_a_late_seek_starts_promptly_and_runs_at_timeline_speed() {
        if !has_ffmpeg() || !has_ffplay() {
            return;
        }
        // Only one keyframe. Starting four seconds in should not play through
        // four seconds of discarded pictures before showing the next frame.
        static LONG_GOP: OnceLock<Vec<u8>> = OnceLock::new();
        let bytes = LONG_GOP.get_or_init(|| {
            encode_mp4(&[
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=64x36:r=30:d=6",
                "-c:v",
                "mpeg4",
                "-g",
                "300",
            ])
        });
        let directory = tempfile::tempdir().unwrap();
        let path = write_fixture(&directory, "long-gop.mp4", bytes);
        let mut player = Player::default();
        player.load(path, 180, &Aspect::Landscape, 0);
        player.seek(120);
        wait_for_frame(&mut player);
        let ready = player.frame_ready().unwrap();
        let start = Instant::now();
        player.toggle();
        tokio::time::timeout(Duration::from_secs(2), async {
            while player.position() < 126 && player.is_playing() {
                if let Some(wait) = player.tick() {
                    tokio::time::sleep(wait).await;
                } else if player.is_playing() {
                    ready.notified().await;
                }
            }
        })
        .await
        .expect("Play stalled after seek");
        assert!(player.is_playing(), "{:?}", player.error());
        let advanced = player.position() - 120;
        assert!(
            advanced as f64 <= start.elapsed().as_secs_f64() * FPS + 1.0,
            "decoded frames ran ahead of the clock"
        );
        player.pause();
        let paused = player.position();
        assert!(player.settled().is_some());
        player.tick();
        assert_eq!(player.position(), paused);
    }

    #[test]
    fn rapid_seek_keeps_latest_frame_and_clear_discards_it() {
        if !has_ffmpeg() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let path = write_fixture(&directory, "proxy.mp4", tiny_testsrc_60f());
        let mut player = Player::default();
        player.load(path, 60, &Aspect::Portrait, 0);
        player.seek(5);
        player.seek(40);
        wait_for_frame(&mut player);
        assert_eq!(player.position(), 40);
        player.seek(15);
        player.clear();
        thread::yield_now();
        player.tick();
        assert_eq!(player.position(), 0);
        assert!(player.image().is_none());
        assert!(!player.needs_tick());
    }

    // Failure cases: a phone's portrait video is squeezed into a landscape box, a small one is
    // blown up, or an odd side breaks the encoder's rules.
    #[test]
    fn within_bounds_preserves_aspect_ratio_and_even_dimensions() {
        assert_eq!(within(1920, 1080), (960, 540));
        assert_eq!(within(1080, 1920), (540, 960));
        assert_eq!(within(321, 181), (322, 182));
        assert_eq!(within(1, 1), (2, 2));
    }

    #[test]
    fn decodes_each_preview_aspect_at_its_native_dimensions() {
        if !has_ffmpeg() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let path = write_fixture(&directory, "sample.mp4", tiny_testsrc_12f());
        for (aspect, width, height, frames) in [
            (Aspect::Portrait, 360_u32, 640_u32, 3),
            (Aspect::Landscape, 640, 360, 12),
            (Aspect::Square, 640, 640, 3),
        ] {
            let mut player = Player::default();
            player.load(path.clone(), frames, &aspect, 0);
            wait_for_frame(&mut player);
            assert_eq!(
                player.shown.as_ref().unwrap().image.size(0),
                gpui::size(width.into(), height.into())
            );
            // Even after a seek, the first frame follows the last inside the
            // same stream. Reading ahead must not move the paused playhead.
            let first = player.settled().unwrap();
            player.seek(frames - 2);
            wait_for_frame(&mut player);
            let next = || {
                player
                    .pictures
                    .as_ref()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap()
                    .image
            };
            let last = next();
            assert!(last.as_bytes(0).unwrap() != first.as_bytes(0).unwrap());
            let replay = next();
            assert!(replay.as_bytes(0).unwrap() == first.as_bytes(0).unwrap());
            if frames == 3 {
                // Frame one was also the seek target. Its pixels need decoding only once.
                assert!(Arc::ptr_eq(&next(), &player.settled().unwrap()));
            }
            assert_eq!(player.position(), frames - 2);
        }
    }

    #[test]
    fn dragging_a_preview_tracks_both_directions_without_restarting_playback() {
        if !has_ffmpeg() {
            return;
        }
        static SCRUB: OnceLock<Vec<u8>> = OnceLock::new();
        let bytes = SCRUB.get_or_init(|| {
            encode_mp4(&[
                "-f",
                "lavfi",
                "-i",
                "color=red:s=640x360:r=30:d=1",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=640x360:r=30:d=1",
                "-filter_complex",
                "[0:v][1:v]concat=n=2:v=1:a=0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-g",
                "12",
            ])
        });
        let directory = tempfile::tempdir().unwrap();
        let file = write_fixture(&directory, "scrub.mp4", bytes);
        let mut player = Player::default();
        player.load(file, 60, &Aspect::Landscape, 42);
        wait_for_frame(&mut player);
        assert_eq!(player.position(), 42);
        assert!(player.settled().unwrap().as_bytes(0).unwrap()[0] > 200);
        let deadline = Instant::now() + Duration::from_secs(10);
        while player.scrub.as_ref().unwrap().get(59).is_none() {
            assert!(Instant::now() < deadline, "scrub cache did not fill");
            thread::sleep(Duration::from_millis(5));
        }
        let (decoder, requests) = mpsc::channel();
        let original = std::mem::replace(&mut player.worker.as_mut().unwrap().decoder, decoder);
        for frame in [49, 29, 30, 1, 54, 0] {
            player.scrub(frame);
            assert!(
                requests.try_iter().flatten().next().is_none(),
                "drag restarted FFmpeg"
            );
            let bytes = player.on_screen().unwrap().image.as_bytes(0).unwrap();
            assert_eq!(bytes[0] > bytes[2], frame >= 30, "wrong color at {frame}");
            assert_eq!(player.position(), frame);
        }
        #[cfg(target_os = "macos")]
        {
            // The streaming worker is still disconnected. Mouse-up must deliver
            // a sharp picture without waiting for FFmpeg to start.
            player.scrub(42);
            player.seek(42);
            wait_for_frame(&mut player);
            let still = player.settled().unwrap();
            assert_eq!(still.as_bytes(0).unwrap().len(), 640 * 360 * 4);
            assert!(still.as_bytes(0).unwrap()[0] > 200);
        }
        player.worker.as_mut().unwrap().decoder = original;
        player.scrub(59);
        player.seek(59);
        wait_for_frame(&mut player);
        let frame = player.settled().unwrap();
        assert_eq!(frame.as_bytes(0).unwrap().len(), 640 * 360 * 4);
        assert!(frame.as_bytes(0).unwrap()[0] > 200);
        // Seeking within the last GOP must wrap to frame zero. Neither the
        // native still nor the streaming decoder can repeat the blue tail.
        let replay = player
            .pictures
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert!(replay.image.as_bytes(0).unwrap()[2] > 200);
        player.clear();
        assert!(player.scrub.is_none());
        assert!(player.image().is_none());
    }
}
