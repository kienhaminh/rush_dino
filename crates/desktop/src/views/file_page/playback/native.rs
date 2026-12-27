//! VideoToolbox decodes into IOSurfaces. Give AVFoundation future timestamps
//! so presentation continues across both UI stalls and decoder scheduling gaps.
mod bridge;
mod cache;

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard, Weak},
    thread,
};

use tokio::sync::Notify;

use super::{Clock, Decode, Request, Shown};
use crate::models::video_media::PlaybackPressure;
pub(super) use bridge::{Display, host_time, priority, trace};
use bridge::{Pixel, Reader};

// A parked decoder holds just enough to start immediately. Once running,
// keep 27 frames in AVFoundation and at least three more ready to submit.
const PARKED: usize = 12;
const RESERVE: usize = 30;
const MAX_RESERVE: usize = 42;
const LOW: usize = 5;

#[derive(Default)]
struct Buffer {
    target: usize,
    healthy: usize,
}

impl Buffer {
    fn limit(&self, mode: &Decode, index: u64) -> usize {
        // Give a slow reopen extra time without enlarging the steady queue.
        // Read its tail and the first replay frame up to 1.4 seconds ahead.
        if let Decode::Preview { frames } = *mode
            && frames > MAX_RESERVE as u64
            && (index == 0 || frames - index <= MAX_RESERVE as u64)
        {
            return MAX_RESERVE;
        }
        self.target
    }

    // Grow quickly on a dip. Release extra surfaces slowly after 5 healthy seconds.
    fn consumed(&mut self, left: usize) {
        if left < LOW {
            self.target = (self.target + 3).min(MAX_RESERVE);
            self.healthy = 0;
        } else if left + 2 >= self.target {
            self.healthy += 1;
            if self.healthy >= 150 {
                self.target = (self.target - 1).max(RESERVE);
                self.healthy = 0;
            }
        } else {
            self.healthy = 0;
        }
    }
}

#[derive(Clone)]
struct Frame {
    // Monotonic across replays, so the next pass cannot leak into the current one.
    number: u64,
    pixel: Arc<Pixel>,
    light: Option<Arc<gpui::RenderImage>>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Frame>,
    current: Option<Frame>,
    still: Option<Frame>,
    reader: Weak<bridge::Cancellation>,
    buffer: Buffer,
    clock: Option<Clock>,
    host_start: f64,
    continuing: bool,
    pass: u64,
    stopped: bool,
    failed: bool,
}

impl State {
    fn visible(&self) -> Option<&Frame> {
        self.current
            .as_ref()
            .filter(|f| f.number >= self.pass)
            .or_else(|| self.queue.front())
    }

    fn full(&self, mode: &Decode, index: u64, direct: bool) -> bool {
        let limit = if self.clock.is_some() {
            self.buffer.limit(mode, index)
        } else if direct {
            // Open the continuation before Play even on a full cache hit.
            cache::LENGTH + 1
        } else {
            PARKED
        };
        self.queue.len() >= limit
    }
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    frames: u64,
    pressure: PlaybackPressure,
    ready: Arc<Notify>,
}

pub(super) struct Stream {
    shared: Arc<Shared>,
    surface: Option<Display>,
}

pub(super) struct Producer(Arc<Shared>);

impl Stream {
    pub(super) fn new(
        surface: Display,
        frames: u64,
        pressure: PlaybackPressure,
        ready: Arc<Notify>,
    ) -> (Self, Producer) {
        let shared = Arc::new(Shared::new(frames, pressure, ready));
        (
            Self {
                shared: shared.clone(),
                surface: Some(surface),
            },
            Producer(shared),
        )
    }

    pub(super) fn play(&mut self, mut clock: Clock, replay: bool) {
        let mut state = self.shared.lock();
        if state.failed {
            return;
        }
        if replay {
            state.pass += self.shared.frames;
        }
        bridge::trace("play", clock.first, state.queue.len());
        clock.first += state.pass;
        state.host_start = bridge::host_time(clock.start);
        state.continuing = clock.start > std::time::Instant::now();
        state.clock = Some(clock);
        if clock.start <= std::time::Instant::now() {
            self.shared.pressure.set(state.queue.len() < LOW);
        }
        self.shared.wake.notify_all();
        state.still = None;
        drop(state);
        self.start_presenter();
    }

    fn start_presenter(&mut self) {
        if let Some(surface) = self.surface.take() {
            let shared = self.shared.clone();
            thread::spawn(move || {
                shared.present(|frame, clock, deadline, restart| {
                    surface.present(&frame.pixel, deadline, restart, || shared.active(clock))
                })
            });
        }
    }

    // Use the same fixed origin as the video samples. Re-converting Instant
    // every paint would restart the Core Animation layer on clock jitter.
    pub(super) fn playhead_clock(&self) -> Option<(u64, f64)> {
        let state = self.shared.lock();
        Some((
            state.clock?.first.checked_sub(state.pass)?,
            state.host_start,
        ))
    }

    pub(super) fn position(&self) -> Option<u64> {
        let state = self.shared.lock();
        state.current.as_ref()?.number.checked_sub(state.pass)
    }

    pub(super) fn sample(&self) -> Option<(u64, Option<Arc<gpui::RenderImage>>)> {
        let state = self.shared.lock();
        let current = state.current.as_ref()?;
        let position = current.number.checked_sub(state.pass)?;
        bridge::trace("ui", position, 0);
        Some((position, current.light.clone()))
    }

    pub(super) fn buffered(&self) -> bool {
        let state = self.shared.lock();
        !state.failed && !state.queue.is_empty()
    }

    pub(super) fn failed(&self) -> bool {
        self.shared.lock().failed
    }

    pub(super) fn snapshot(&self, size: (u32, u32)) -> Option<Shown> {
        let pixel = self.shared.lock().visible()?.pixel.clone();
        pixel.snapshot(size)
    }

    // The initial frame remains in the queue. Its audio and timestamp must
    // start at the seek target, unlike a resume from a consumed frame.
    pub(super) fn park(&mut self) -> Option<u64> {
        let mut state = self.shared.lock();
        self.stop_clock(&mut state);
        let frame = state.visible()?.clone();
        let index = frame.number % self.shared.frames;
        state.still = Some(frame);
        self.shared.wake.notify_all();
        drop(state);
        self.start_presenter();
        Some(index)
    }

    fn stop_clock(&self, state: &mut State) {
        if state.clock.take().is_some() {
            bridge::trace(
                "pause",
                state.visible().map_or(0, |f| f.number % self.shared.frames),
                state.queue.len(),
            );
            self.shared.pressure.set(false);
        }
    }

    pub(super) fn pause(&self, size: (u32, u32)) -> Option<(u64, Shown)> {
        let frame = {
            let mut state = self.shared.lock();
            self.stop_clock(&mut state);
            self.shared.wake.notify_all();
            state.current.clone()?
        };
        Some((
            frame.number % self.shared.frames,
            frame.pixel.snapshot(size)?,
        ))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        self.shared.stop(&mut state);
    }
}

impl Shared {
    fn new(frames: u64, pressure: PlaybackPressure, ready: Arc<Notify>) -> Self {
        Self {
            state: Mutex::new(State {
                buffer: Buffer {
                    target: RESERVE,
                    ..Default::default()
                },
                ..Default::default()
            }),
            wake: Condvar::new(),
            frames,
            pressure,
            ready,
        }
    }

    fn stop(&self, state: &mut State) {
        state.stopped = true;
        if state.clock.take().is_some() {
            self.pressure.set(false);
        }
        if let Some(reader) = state.reader.upgrade() {
            reader.cancel();
        }
        self.wake.notify_all();
    }

    // A panic can leave queue indices and timestamps out of sync. Cancel the
    // reader and retire this stream. Player::tick handles the failure as it
    // would a decoder error. Never let Drop or a waiting worker panic again.
    fn poisoned<'a>(&self, mut state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.stop(&mut state);
        *state = State {
            stopped: true,
            failed: true,
            ..Default::default()
        };
        self.state.clear_poison();
        self.ready.notify_one();
        state
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|err| self.poisoned(err.into_inner()))
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.wake
            .wait(state)
            .unwrap_or_else(|err| self.poisoned(err.into_inner()))
    }

    fn fail(&self) {
        let mut state = self.lock();
        if !state.stopped {
            state.failed = true;
            self.ready.notify_one();
            self.wake.notify_all();
        }
    }

    fn active(&self, clock: Option<Clock>) -> bool {
        let state = self.lock();
        !state.stopped && !state.failed && state.clock.map(|c| c.start) == clock.map(|c| c.start)
    }

    fn present(&self, mut submit: impl FnMut(&Frame, Option<Clock>, f64, bool) -> bool) {
        bridge::priority(true);
        // Keep scheduled buffers until their deadline so pause can snapshot the
        // visible picture, and resume can requeue the future frames after flush.
        const LEAD: std::time::Duration = std::time::Duration::from_millis(900);
        let mut origin = None;
        let mut scheduled = 0;
        let mut state = self.lock();
        while !state.stopped && !state.failed {
            if let Some(frame) = state.still.take() {
                drop(state);
                bridge::trace("park", frame.number % self.frames, 0);
                if !submit(&frame, None, 0.0, true) {
                    self.fail();
                    return;
                }
                state = self.lock();
                continue;
            }
            let (Some(clock), Some(next)) = (state.clock, state.queue.front()) else {
                state = self.wait(state);
                continue;
            };
            if origin != Some(clock.start) {
                origin = Some(clock.start);
                scheduled = clock.first;
            }
            if next.number < clock.first {
                state.queue.pop_front();
                self.wake.notify_all();
                continue;
            }
            let end = state.pass + self.frames;
            let now = std::time::Instant::now();
            if next.number < scheduled && clock.deadline(next.number) <= now {
                state.current = state.queue.pop_front();
                let left = state.queue.len();
                state.buffer.consumed(left);
                self.pressure.set(left < LOW && scheduled < end);
                self.wake.notify_all();
                continue;
            }
            let upcoming = state
                .queue
                .iter()
                .find(|f| f.number >= scheduled && f.number < end);
            if let Some(frame) = upcoming
                && clock.deadline(frame.number) <= now + LEAD
            {
                let frame = frame.clone();
                let deadline = state.host_start + (frame.number - clock.first) as f64 / super::FPS;
                let restart = frame.number == clock.first && !state.continuing;
                scheduled = frame.number + 1;
                let left = state.queue.len();
                drop(state);
                bridge::trace("submit", frame.number % self.frames, left);
                if !submit(&frame, Some(clock), deadline, restart) {
                    self.fail();
                    return;
                }
                state = self.lock();
                continue;
            }
            if next.number >= end {
                state = self.wait(state);
                continue;
            }
            let visible = clock.deadline(next.number);
            let wake_at =
                upcoming.map_or(visible, |f| visible.min(clock.deadline(f.number) - LEAD));
            state = match self
                .wake
                .wait_timeout(state, wake_at.saturating_duration_since(now))
            {
                Ok((state, _)) => state,
                Err(err) => self.poisoned(err.into_inner().0),
            };
        }
    }
}

impl Producer {
    pub(super) fn decode(self, request: &Request) {
        bridge::priority(false);
        if self.read(request).is_none() {
            self.0.fail();
        }
    }

    fn read(&self, request: &Request) -> Option<()> {
        let shared = &self.0;
        let mut number = request.frame;
        let mut reader = None;
        let mut cut = shared.frames;
        let mut cache = Vec::new();
        let mut prefix = VecDeque::new();
        let (mut asset, mut key) = (0, 0);
        let mut first = 0;
        let mut light = None;
        loop {
            let index = number % shared.frames;
            let mut state = shared.lock();
            while !state.stopped
                && !state.failed
                && state.full(&request.mode, index, request.source.is_some())
            {
                state = shared.wait(state);
            }
            if state.stopped || state.failed {
                return Some(());
            }
            // Only sample the surrounding light when decoding comfortably ahead.
            let update_light = number.is_multiple_of(6) && state.queue.len() >= LOW;
            drop(state);
            bridge::trace("read", index, 0);
            if number == request.frame || index == 0 || index == cut {
                reader = None;
                if let Some(timeline) = &request.source {
                    let slot = timeline.index(index);
                    let clip = timeline.clips.get(slot)?;
                    first = clip.first;
                    cut = clip.end;
                    (asset, key) = timeline.keys(clip)?;
                    prefix = cache::get(key, (index - first) as usize).into();
                    bridge::trace("source", index, slot);
                    bridge::trace(
                        if prefix.is_empty() {
                            "cache_miss"
                        } else {
                            "cache_hit"
                        },
                        index,
                        prefix.len(),
                    );
                }
            }
            let pixel = if let Some(pixel) = prefix.pop_front() {
                pixel
            } else if let Some(pixel) = cache.get(index as usize) {
                Arc::clone(pixel)
            } else {
                if reader.is_none() {
                    let opened = if let Some(timeline) = &request.source {
                        Reader::source(timeline, index, asset)?.0
                    } else {
                        Reader::open(&request.path, index)?
                    };
                    let mut state = shared.lock();
                    if state.stopped || state.failed {
                        return Some(());
                    }
                    state.reader = opened.cancellation();
                    drop(state);
                    reader = Some(opened);
                }
                let pixel = Arc::new(reader.as_mut()?.next()?);
                if request.source.is_some() {
                    cache::remember(key, (index - first) as usize, &pixel);
                } else if shared.frames <= super::CACHE_FRAMES && cache.len() as u64 == index {
                    cache.push(pixel.clone());
                }
                pixel
            };
            if number == request.frame && request.source.is_none() {
                let still = pixel.snapshot(request.dimensions)?;
                if let Some(first) = &request.first {
                    first.send(still);
                } else if request.pictures.send(Ok(still)).is_ok() {
                    shared.ready.notify_one();
                }
            }
            if update_light {
                light = pixel.light();
            }
            let mut state = shared.lock();
            if state.stopped || state.failed {
                return Some(());
            }
            state.queue.push_back(Frame {
                number,
                pixel,
                light: light.clone(),
            });
            bridge::trace("ready", index, state.queue.len());
            if number == request.frame && request.source.is_some() {
                shared.ready.notify_one();
            }
            shared.wake.notify_all();
            number += 1;
            if number == shared.frames && matches!(request.mode, Decode::Window) {
                return Some(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_stream_stops_and_wakes_the_player_even_on_drop() {
        use futures::FutureExt as _;

        for drop_first in [false, true] {
            let shared = Arc::new(Shared::new(8, PlaybackPressure::default(), Arc::default()));
            let mut stream = Stream {
                shared: shared.clone(),
                surface: None,
            };
            let clock = Clock {
                start: std::time::Instant::now(),
                first: 0,
            };
            stream.play(clock, false);
            let worker = shared.clone();
            let crashed = thread::spawn(move || {
                let _guard = worker.lock();
                panic!("interrupted while updating the playback queue");
            });
            assert!(crashed.join().is_err());
            if !drop_first {
                assert!(stream.failed());
                stream.play(clock, false);
                assert!(stream.playhead_clock().is_none());
            }
            drop(stream);
            assert!(!shared.active(None));
            assert!(shared.lock().stopped);
            assert!(shared.ready.notified().now_or_never().is_some());
            assert!(!shared.state.is_poisoned());
        }
    }

    #[test]
    fn direct_reader_seeks_into_reordered_source_and_composites_only_active_layers() {
        use crate::views::file_page::playback::source::Timeline;
        use rushdino_video::{Aspect, Edit, Project};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.mp4");
        let marker = dir.path().join("overlay.png");
        let Ok(status) = crate::models::video_media::tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=160x90:r=30:d=2,drawbox=c=red:t=fill:enable='gte(n,30)'",
                "-c:v",
                "libx264",
            ])
            .arg(&source)
            .status()
        else {
            return;
        };
        assert!(status.success());
        image::RgbaImage::from_pixel(16, 16, image::Rgba([0, 255, 0, 255]))
            .save(&marker)
            .unwrap();
        let mut project = Project::new("Source");
        project.aspect = Aspect::Landscape;
        project
            .apply(Edit::Append {
                path: "source.mp4".into(),
                duration_us: 2_000_000,
            })
            .unwrap();
        project.apply(Edit::Split { at: 30 }).unwrap();
        project.clips.swap(0, 1);
        project
            .apply(Edit::Speed {
                index: 0,
                speed: 2.0,
            })
            .unwrap();
        project
            .apply(Edit::AddOverlay {
                path: "overlay.png".into(),
                start: 14,
                end: 16,
            })
            .unwrap();
        let files = std::collections::HashMap::from([
            ("source.mp4".to_string(), source),
            ("overlay.png".to_string(), marker),
        ]);
        let timeline = Timeline::new(&project, &files).unwrap();
        let dominant = |reader: &mut Reader, channel: usize| {
            let image = reader.next().unwrap().snapshot((640, 360)).unwrap().image;
            let bytes = image.as_bytes(0).unwrap();
            assert!(bytes[(180 * 640 + 320) * 4 + channel] > 180);
        };
        let (mut reader, end) =
            Reader::source(&timeline, 13, timeline.keys(&timeline.clips[0]).unwrap().0).unwrap();
        assert_eq!(end, 15);
        dominant(&mut reader, 2); // Red from the second half, at 2×.
        dominant(&mut reader, 1);
        let (mut reader, end) =
            Reader::source(&timeline, 15, timeline.keys(&timeline.clips[0]).unwrap().0).unwrap();
        assert_eq!(end, 45);
        dominant(&mut reader, 1); // Still overlay straddles a cut.
        dominant(&mut reader, 0); // Blue from the first half.
        reader.cancellation().upgrade().unwrap().cancel();
        assert!(reader.next().is_none());
    }

    #[test]
    fn replay_opens_before_the_short_reserve_can_run_out() {
        let buffer = Buffer {
            target: RESERVE,
            ..Default::default()
        };
        let preview = Decode::Preview { frames: 9000 };
        assert_eq!(buffer.limit(&preview, 8957), RESERVE);
        for index in (8958..9000).chain([0]) {
            assert_eq!(buffer.limit(&preview, index), MAX_RESERVE);
        }
        assert_eq!(buffer.limit(&preview, 1), RESERVE);
        assert_eq!(buffer.limit(&Decode::Window, 0), RESERVE);
        assert_eq!(buffer.limit(&Decode::Preview { frames: 8 }, 7), RESERVE);
    }

    #[test]
    fn buffer_recovers_after_sustained_pressure_and_stays_bounded() {
        let mut buffer = Buffer {
            target: RESERVE,
            ..Default::default()
        };
        for _ in 0..60 {
            buffer.consumed(0);
        }
        assert_eq!(buffer.target, MAX_RESERVE);
        for _ in 0..4500 {
            buffer.consumed(buffer.target - 1);
        }
        assert_eq!(buffer.target, RESERVE);
    }

    #[test]
    fn native_preview_advances_without_ui_ticks_and_holds_until_replay() {
        use std::{
            sync::mpsc,
            time::{Duration, Instant},
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clip.mp4");
        let Ok(status) = crate::models::video_media::tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=160x90:r=30,drawbox=c=red:t=fill:enable='gte(n,4)'",
                "-frames:v",
                "8",
                "-c:v",
                "libx264",
            ])
            .arg(&path)
            .status()
        else {
            return;
        };
        assert!(status.success());
        let shared = Arc::new(Shared::new(8, PlaybackPressure::default(), Arc::default()));
        let (pictures, receive) = mpsc::sync_channel(1);
        let request = Request {
            native: None,
            source: None,
            first: None,
            path,
            frame: 6,
            mode: Decode::Preview { frames: 8 },
            dimensions: (160, 90),
            pictures,
        };
        let producer = Producer(shared.clone());
        let worker = thread::spawn(move || producer.decode(&request));
        let deadline = Duration::from_secs(5);
        let still = receive.recv_timeout(deadline).unwrap().unwrap();
        assert!(still.image.as_bytes(0).unwrap()[2] > 180);
        let mut stream = Stream {
            shared: shared.clone(),
            surface: None,
        };
        let (shown, frames) = mpsc::channel();
        let presenter = thread::spawn(move || {
            shared.present(|frame, _, deadline, restart| {
                shown.send((frame.number, deadline, restart)).is_ok()
            })
        });
        stream.play(
            Clock {
                start: Instant::now(),
                first: 6,
            },
            false,
        );
        // The UI makes no tick calls. The presenter must stop itself on the red tail.
        let (first, at, restart) = frames.recv_timeout(deadline).unwrap();
        assert_eq!((first, restart), (6, true));
        let (last, end, restart) = frames.recv_timeout(deadline).unwrap();
        assert_eq!((last, restart), (7, false));
        assert!((end - at - 1.0 / super::super::FPS).abs() < 1e-6);
        assert!(frames.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(stream.pause((160, 90)).unwrap().0, 7);
        stream.play(
            Clock {
                start: Instant::now(),
                first: 0,
            },
            true,
        );
        let (first, _, restart) = frames.recv_timeout(deadline).unwrap();
        assert_eq!((first, restart), (8, true));
        let until = Instant::now() + deadline;
        while stream.position().is_none() {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        let (_, blue) = stream.pause((160, 90)).unwrap();
        assert!(blue.image.as_bytes(0).unwrap()[0] > 180);
        drop(stream);
        worker.join().unwrap();
        presenter.join().unwrap();
    }
}
