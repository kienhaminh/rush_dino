//! Immutable mapping from edited frame numbers to local camera files.
//! Only the current decoder and the two sides of an audio cut need to be open.
use std::{
    collections::HashMap,
    ffi::{CString, c_char, c_void},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use rushdino_video::{Project, Retouch};
use tokio::sync::Notify;

use super::{Clock, FPS, Sound, native, preview_size};

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Spec {
    start: f64,
    speed: f64,
    duration: f64,
    exposure: f64,
    saturation: f64,
    contrast: f64,
    width: u32,
    height: u32,
    fill: u32,
    pub(super) cache_key: u64,
}

pub(super) struct Clip {
    pub(super) file: CString,
    pub(super) first: u64,
    pub(super) end: u64,
    pub(super) spec: Spec,
    volume: f64,
    fade: f64,
}

pub(super) struct Layer {
    pub(super) file: CString,
    pub(super) first: u64,
    pub(super) end: u64,
}

pub(super) struct Timeline {
    pub(super) clips: Vec<Clip>,
    pub(super) layers: Vec<Layer>,
}

fn supported(path: &str, formats: &[&str]) -> bool {
    Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| formats.iter().any(|f| ext.eq_ignore_ascii_case(f)))
}

impl Timeline {
    // Don't omit edits that require the compositor or feed video formats that
    // may reference remote playlists to AVFoundation.
    pub(super) fn supports(project: &Project) -> bool {
        !project.clips.is_empty()
            && project.captions.is_empty()
            && project.titles.is_empty()
            && project.clips.iter().all(|c| {
                !c.denoise
                    && c.zoom.unwrap_or(1.0) == 1.0
                    && c.retouch == Retouch::default()
                    && supported(&c.path, &["mp4", "mov", "m4v"])
            })
            && project
                .overlays
                .iter()
                .all(|o| supported(&o.path, &["jpg", "jpeg", "png", "webp"]))
    }

    pub(super) fn new(project: &Project, paths: &HashMap<String, PathBuf>) -> Option<Self> {
        let file = |name: &str| CString::new(paths.get(name)?.as_os_str().as_encoded_bytes()).ok();
        let (width, height) = preview_size(&project.aspect);
        let mut first = 0;
        let mut clips = Vec::with_capacity(project.clips.len());
        for c in &project.clips {
            let duration = c.frames as f64 / FPS;
            let end = first + c.frames;
            clips.push(Clip {
                file: file(&c.path)?,
                first,
                end,
                volume: c.volume,
                fade: (c.fade_ms as f64 / 1000.0).min(duration / 2.0),
                spec: Spec {
                    start: c.source_us as f64 / 1e6,
                    duration,
                    speed: c.speed,
                    exposure: c.exposure,
                    saturation: c.saturation,
                    contrast: c.contrast,
                    width,
                    height,
                    fill: project.fill_frame.into(),
                    cache_key: 0,
                },
            });
            first = end;
        }
        let layers = project
            .overlays
            .iter()
            .map(|o| {
                Some(Layer {
                    file: file(&o.path)?,
                    first: o.start,
                    end: o.end,
                })
            })
            .collect::<Option<_>>()?;
        Some(Self { clips, layers })
    }

    pub(super) fn index(&self, frame: u64) -> usize {
        self.clips.partition_point(|c| c.end <= frame)
    }
}

// Resolve the revision on the decoder worker at each new clip/seek. A path
// alone is not an identity: a bot may replace a file while the page is open.
fn revision(file: &std::ffi::CStr) -> Option<u64> {
    use std::os::unix::{ffi::OsStrExt as _, fs::MetadataExt as _};
    let path = Path::new(std::ffi::OsStr::from_bytes(file.to_bytes()));
    let m = path.metadata().ok()?;
    Some(fingerprint((
        file,
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )))
}

fn fingerprint(value: impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher as _, RandomState};
    static RANDOM: std::sync::OnceLock<RandomState> = std::sync::OnceLock::new();
    RANDOM.get_or_init(RandomState::new).hash_one(value).max(1)
}

impl Timeline {
    // The decoder is keyed by media. Rendered prefixes also depend on all
    // pixel edits, including the exact relative timing and z-order of layers.
    pub(super) fn keys(&self, clip: &Clip) -> Option<(u64, u64)> {
        let spec = clip.spec;
        let asset = revision(&clip.file)?;
        let mut prefix = fingerprint((
            asset,
            spec.start.to_bits(),
            spec.speed.to_bits(),
            spec.duration.to_bits(),
            spec.exposure.to_bits(),
            spec.saturation.to_bits(),
            spec.contrast.to_bits(),
            spec.width,
            spec.height,
            spec.fill,
        ));
        for layer in &self.layers {
            if layer.end <= clip.first || layer.first >= clip.end {
                continue;
            }
            prefix = fingerprint((
                prefix,
                revision(&layer.file)?,
                layer.first.saturating_sub(clip.first),
                layer.end.min(clip.end) - clip.first,
            ));
        }
        Some((asset, prefix))
    }
}

unsafe extern "C" {
    fn rd_source_audio_new(
        path: *const c_char,
        start: f64,
        speed: f64,
        duration: f64,
        volume: f64,
        fade: f64,
        opening_key: u64,
    ) -> *mut c_void;
    fn rd_source_audio_prepare(ptr: *mut c_void, position: f64) -> bool;
    fn rd_source_audio_failed(ptr: *mut c_void) -> bool;
    fn rd_source_audio_play(ptr: *mut c_void, position: f64, host_start: f64) -> bool;
    fn rd_source_audio_pause(ptr: *mut c_void);
    fn rd_source_audio_drop(ptr: *mut c_void, keep_opening: bool);
}

// A live voice belongs to one audio worker. Only the first clip is worth
// priming when closing the editor. A changed trim, mix or file is a miss.
impl Clip {
    fn audio_key(&self) -> Option<u64> {
        if self.first != 0 || self.volume == 0. {
            return None;
        }
        Some(fingerprint((
            revision(&self.file)?,
            self.spec.start.to_bits(),
            self.spec.speed.to_bits(),
            self.spec.duration.to_bits(),
            self.volume.to_bits(),
            self.fade.to_bits(),
        )))
    }
}

struct Voice {
    ptr: NonNull<c_void>,
    keep_opening: bool,
}
impl Voice {
    fn new(c: &Clip) -> Option<Self> {
        // SAFETY: the validated path and edited clip parameters live through the call.
        NonNull::new(unsafe {
            rd_source_audio_new(
                c.file.as_ptr(),
                c.spec.start,
                c.spec.speed,
                c.spec.duration,
                c.volume,
                c.fade,
                c.audio_key().unwrap_or_default(),
            )
        })
        .map(|ptr| Self {
            ptr,
            keep_opening: false,
        })
    }
    fn prime(&self, position: f64) -> bool {
        // SAFETY: prepare and the other operations run serially on this worker.
        unsafe { rd_source_audio_prepare(self.ptr.as_ptr(), position) }
    }
    fn failed(&self) -> bool {
        // SAFETY: the native reader synchronizes its status with the audio queue.
        unsafe { rd_source_audio_failed(self.ptr.as_ptr()) }
    }
    fn start(&self, position: f64, at: Instant) -> bool {
        // SAFETY: all operations use this worker's retained audio object.
        unsafe { rd_source_audio_play(self.ptr.as_ptr(), position, native::host_time(at)) }
    }
    fn pause(&self) {
        // SAFETY: same owner and lifetime as start.
        unsafe { rd_source_audio_pause(self.ptr.as_ptr()) }
    }
}
impl Drop for Voice {
    fn drop(&mut self) {
        // SAFETY: balances the single retain returned by rd_source_audio_new.
        unsafe { rd_source_audio_drop(self.ptr.as_ptr(), self.keep_opening) }
    }
}

struct Playing {
    clock: Clock,
    failed: tokio::sync::oneshot::Sender<String>,
    next: Option<Voice>,
}

struct Audio {
    timeline: Arc<Timeline>,
    index: usize,
    current: Option<Voice>,
    playing: Option<Playing>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Audio {
    fn clear(&mut self) {
        self.playing = None;
        if let Some(mut voice) = self.current.take() {
            voice.keep_opening = self.index == 0;
        }
    }

    fn pause(&mut self) {
        self.playing = None;
        if let Some(voice) = &self.current {
            voice.pause();
        }
    }
    fn prepare(&mut self, frame: u64) {
        self.pause();
        let index = self.timeline.index(frame);
        if self.index != index || self.current.is_none() {
            self.index = index;
            self.current = self.timeline.clips.get(index).and_then(Voice::new);
        }
        if let Some(voice) = &self.current {
            let pos = (frame - self.timeline.clips[index].first) as f64 / FPS;
            if !voice.prime(pos) {
                self.current = None;
            } else {
                native::trace("audio_ready", frame, index);
            }
        }
    }
    fn fail(&mut self, ready: &Notify) {
        if let Some(playing) = self.playing.take() {
            let _ = playing.failed.send("Could not start source audio".into());
            ready.notify_one();
        }
        self.pause();
    }

    // Open the successor on the sound worker before its cut. Keep the old
    // voice alive through its fade, even if GPUI has not repainted yet.
    fn advance(&mut self, ready: &Notify) -> Option<Duration> {
        loop {
            let playing = self.playing.as_mut()?;
            if playing.failed.is_closed() {
                self.pause();
                return None;
            }
            if self.current.as_ref().is_some_and(Voice::failed)
                || playing.next.as_ref().is_some_and(Voice::failed)
            {
                self.fail(ready);
                return None;
            }
            const CHECK: Duration = Duration::from_millis(250);
            let Some(next) = self.timeline.clips.get(self.index + 1) else {
                return Some(CHECK);
            };
            let cut = playing.clock.deadline(next.first);
            if playing.next.is_none() {
                let wait = cut
                    .saturating_duration_since(Instant::now())
                    .saturating_sub(Duration::from_millis(800));
                if !wait.is_zero() {
                    return Some(wait.min(CHECK));
                }
                let Some(voice) = Voice::new(next) else {
                    self.fail(ready);
                    return None;
                };
                if playing.failed.is_closed() {
                    self.pause();
                    return None;
                }
                if !voice.start(0., cut) {
                    self.fail(ready);
                    return None;
                }
                native::trace("audio_cut", next.first, self.index + 1);
                playing.next = Some(voice);
            }
            if let Some(delay) = cut.checked_duration_since(Instant::now()) {
                return Some(delay.min(CHECK));
            }
            self.index += 1;
            self.current = playing.next.take();
        }
    }
}

pub(super) fn run_audio(
    timeline: Arc<Timeline>,
    receiver: mpsc::Receiver<Sound>,
    ready: Arc<Notify>,
) {
    // Match the picture decoder even when a background task opened the edit.
    // The first PCM read competes with thumbnail generation on a busy machine.
    native::priority(false);
    let mut audio = Audio {
        timeline,
        index: 0,
        current: None,
        playing: None,
    };
    loop {
        let command = match audio.advance(&ready) {
            Some(wait) => match receiver.recv_timeout(wait) {
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(command) => command,
            },
            None => match receiver.recv() {
                Ok(command) => command,
                Err(_) => return,
            },
        };
        match command {
            Sound::Prepare(_, frame) => audio.prepare(frame),
            Sound::Pause => audio.pause(),
            Sound::Clear => audio.clear(),
            Sound::Play {
                frame,
                since,
                failed,
                ..
            } => {
                if failed.is_closed() {
                    continue;
                }
                if audio.index != audio.timeline.index(frame) || audio.current.is_none() {
                    audio.prepare(frame);
                }
                if failed.is_closed() {
                    continue;
                }
                audio.playing = Some(Playing {
                    clock: Clock {
                        first: frame,
                        start: since,
                    },
                    failed,
                    next: None,
                });
                if !audio.current.as_ref().is_some_and(|voice| {
                    let position = (frame - audio.timeline.clips[audio.index].first) as f64 / FPS;
                    voice.start(position, since)
                }) {
                    audio.fail(&ready);
                } else {
                    native::trace("audio", frame, audio.index);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_video::{Aspect, Edit};

    fn timeline() -> Project {
        let mut p = Project::new("Direct");
        p.aspect = Aspect::Landscape;
        p.apply(Edit::Append {
            path: "camera.MOV".into(),
            duration_us: 4_000_000,
        })
        .unwrap();
        p.apply(Edit::Split { at: 60 }).unwrap();
        p.apply(Edit::Speed {
            index: 0,
            speed: 2.0,
        })
        .unwrap();
        p
    }

    #[test]
    fn direct_cuts_preserve_the_real_source_offset_and_speed() {
        let p = timeline();
        assert!(Timeline::supports(&p));
        let files = HashMap::from([("camera.MOV".to_string(), PathBuf::from("original.mov"))]);
        let t = Timeline::new(&p, &files).unwrap();
        assert_eq!((t.index(29), t.index(30), t.index(89)), (0, 1, 1));
        assert_eq!(t.clips[0].spec.speed, 2.);
        assert_eq!(t.clips[0].spec.duration, 1.);
        assert_eq!(t.clips[1].spec.start, 2.);
        assert_eq!(t.clips[1].first, 30);
        assert_eq!(t.clips[1].end, 90);
        assert_eq!(t.clips[0].fade, 0.1);
        assert!(Timeline::new(&p, &HashMap::new()).is_none());
    }

    #[test]
    fn decoder_and_rendered_prefixes_invalidate_independently() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("camera.mov");
        std::fs::write(&original, b"camera").unwrap();
        let files = HashMap::from([("camera.MOV".to_string(), original.clone())]);
        let mut t = Timeline::new(&timeline(), &files).unwrap();
        let keys = |t: &Timeline| t.keys(&t.clips[0]).unwrap();
        let audio = t.clips[0].audio_key().unwrap();
        assert!(t.clips[1].audio_key().is_none());
        t.clips[0].volume = 0.5;
        assert_ne!(t.clips[0].audio_key(), Some(audio));
        t.clips[0].volume = 1.;
        let (asset, prefix) = keys(&t);
        assert_eq!(keys(&t), (asset, prefix));
        t.clips[0].spec.exposure = 1.;
        assert_eq!(keys(&t).0, asset);
        assert_eq!(t.clips[0].audio_key(), Some(audio));
        assert_ne!(keys(&t).1, prefix);
        t.clips[0].spec.exposure = 0.;
        let badge = dir.path().join("badge.png");
        std::fs::write(&badge, b"badge").unwrap();
        t.layers.push(Layer {
            file: CString::new(badge.as_os_str().as_encoded_bytes()).unwrap(),
            first: 30,
            end: 50,
        });
        assert_eq!(keys(&t).1, prefix);
        t.layers[0].first = 10;
        let overlaid = keys(&t).1;
        assert_ne!(overlaid, prefix);
        std::fs::write(badge, b"updated badge").unwrap();
        assert_ne!(keys(&t).1, overlaid);
        std::fs::write(original, b"new contents").unwrap();
        assert_ne!(keys(&t).0, asset);
        assert_ne!(t.clips[0].audio_key(), Some(audio));
    }

    #[test]
    fn never_silently_discards_an_edit_or_layer() {
        let mut p = timeline();
        p.clips[0].zoom = Some(1.12);
        assert!(!Timeline::supports(&p));
        p.clips[0].zoom = Some(1.0);
        assert!(Timeline::supports(&p));
        p.clips[0].denoise = true;
        assert!(!Timeline::supports(&p));
        p.clips[0].denoise = false;
        p.clips[1].retouch.smooth = 35.;
        assert!(!Timeline::supports(&p));
        p.clips[1].retouch = Retouch::default();
        p.overlays.push(rushdino_video::Overlay {
            id: "marker".into(),
            path: "label.png".into(),
            start: 15,
            end: 55,
            locked: false,
        });
        assert!(Timeline::supports(&p));
        p.overlays[0].path = "motion.mov".into();
        assert!(!Timeline::supports(&p));
        p.overlays.clear();
        p.titles.push(rushdino_video::Title {
            id: "title".into(),
            text: "Video".into(),
            start: 0,
            end: 10,
            locked: false,
        });
        assert!(!Timeline::supports(&p));
        p.titles.clear();
        p.clips[1].path = "other.webm".into();
        assert!(!Timeline::supports(&p));
    }
}
