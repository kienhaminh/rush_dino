//! Plays a video into the page: a bounded, disposable decoder whose frames, and the light each
//! throws on the page, are made off the UI thread.
use std::{
    io::Read as _,
    path::PathBuf,
    process::{Child, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
};

use gpui::{
    AnyElement, App, ImageSource, IntoElement as _, ObjectFit, RenderImage, Styled as _,
    StyledImage as _, img,
};
use rushdino_video::Aspect;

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
pub(super) struct Shown {
    image: Arc<RenderImage>,
    light: Arc<RenderImage>,
}

#[derive(Default)]
struct Output {
    generation: u64,
    frame: Option<(u64, Shown)>,
    finished: bool,
    error: Option<String>,
}

struct Request {
    generation: u64,
    path: PathBuf,
    frame: u64,
    playing: bool,
    dimensions: (u32, u32),
}

enum Message {
    Start(Request),
    Stop,
    Shutdown,
}

struct Worker {
    sender: mpsc::Sender<Message>,
    output: Arc<Mutex<Output>>,
}

impl Worker {
    fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        let output = Arc::new(Mutex::new(Output::default()));
        let shared = output.clone();
        thread::spawn(move || run_worker(receiver, shared));
        Self { sender, output }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Shutdown);
    }
}

#[derive(Default)]
pub(super) struct Player {
    /// Pictures the page no longer shows, still held by the graphics memory.
    spent: Vec<Arc<RenderImage>>,
    worker: Option<Worker>,
    path: Option<PathBuf>,
    frames: u64,
    dimensions: (u32, u32),
    position: u64,
    playing: bool,
    generation: u64,
    pending: bool,
    /// Where a drag went on to while the last picture was still being decoded.
    next: Option<u64>,
    shown: Option<Shown>,
    /// On screen in place of the last picture until the next one is decoded.
    held: Option<Shown>,
    error: Option<String>,
}

impl Player {
    /// A project's preview, rendered to one of its three shapes.
    pub(super) fn load(&mut self, path: PathBuf, frames: u64, aspect: &Aspect) {
        self.show(path, frames, preview_size(aspect));
    }

    /// Any video file, in its own shape.
    pub(super) fn load_footage(&mut self, path: PathBuf, footage: &Footage) {
        let frames = (footage.duration_us as f64 * FPS / 1_000_000.0).floor() as u64;
        self.show(path, frames.max(1), within(footage.width, footage.height));
    }

    fn show(&mut self, path: PathBuf, frames: u64, dimensions: (u32, u32)) {
        self.clear();
        self.path = Some(path);
        self.frames = frames;
        self.dimensions = dimensions;
        if frames > 0 {
            self.request();
        }
    }

    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(worker) = &self.worker {
            let _ = worker.sender.send(Message::Stop);
        }
        self.path = None;
        self.frames = 0;
        self.position = 0;
        self.playing = false;
        self.pending = false;
        self.next = None;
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
        self.held.take().or_else(|| self.shown.take())
    }

    /// The last picture decoded, once the player rests on it.
    pub(super) fn settled(&self) -> Option<Arc<RenderImage>> {
        let shown = self.shown.as_ref().filter(|_| !self.needs_tick())?;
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
        if self.position >= self.frames.saturating_sub(1) {
            self.position = 0;
        }
        self.playing = true;
        self.request();
    }

    pub(super) fn pause(&mut self) {
        if self.playing {
            self.playing = false;
            self.request();
        }
    }

    pub(super) fn seek(&mut self, frame: u64) {
        if self.path.is_none() || self.frames == 0 {
            return;
        }
        self.position = frame.min(self.frames - 1);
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
        self.generation = self.generation.wrapping_add(1);
        // The last picture stays until the next one is ready, so seeking never blinks.
        self.pending = true;
        self.next = None;
        self.error = None;
        let worker = self.worker.get_or_insert_with(Worker::new);
        if let Ok(mut output) = worker.output.lock() {
            *output = Output {
                generation: self.generation,
                ..Output::default()
            };
        }
        let _ = worker.sender.send(Message::Start(Request {
            generation: self.generation,
            path,
            frame: self.position,
            playing: self.playing,
            dimensions: self.dimensions,
        }));
    }

    pub(super) fn tick(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        let (frame, error, finished) = {
            let Ok(mut output) = worker.output.lock() else {
                return;
            };
            if output.generation != self.generation {
                return;
            }
            (output.frame.take(), output.error.take(), output.finished)
        };
        if error.is_some() {
            let _ = worker.sender.send(Message::Stop);
        }
        if let Some((frame, shown)) = frame {
            self.position = frame.min(self.frames.saturating_sub(1));
            self.replace(Some(shown));
            self.hold(None);
            self.pending = false;
            if let Some(next) = self.next.take() {
                self.position = next;
                self.request();
                return;
            }
        }
        if let Some(error) = error {
            self.error = Some(error);
            self.playing = false;
            self.pending = false;
        }
        if finished {
            self.playing = false;
            self.pending = false;
        }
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
        self.on_screen().map(|shown| {
            img(ImageSource::Render(shown.image.clone()))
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
        self.on_screen().map(|shown| shown.light.clone())
    }
    fn on_screen(&self) -> Option<&Shown> {
        self.held.as_ref().or(self.shown.as_ref())
    }
}

/// Decoded bytes, already blue first, as a picture and its light.
pub(super) fn shown((width, height): (u32, u32), bytes: Vec<u8>) -> Option<Shown> {
    let picture = image::RgbaImage::from_raw(width, height, bytes)?;
    Some(Shown {
        light: light_of_frame(&picture),
        image: Arc::new(RenderImage::new([image::Frame::new(picture)])),
    })
}

fn stop(child: &mut Option<Child>) {
    if let Some(mut child) = child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn run_worker(receiver: mpsc::Receiver<Message>, output: Arc<Mutex<Output>>) {
    let mut decoder = None;
    let mut audio = None;
    let mut reader: Option<thread::JoinHandle<()>> = None;
    while let Ok(mut message) = receiver.recv() {
        // A drag can enqueue many requests; only launch the newest one.
        while let Ok(next) = receiver.try_recv() {
            message = next;
        }
        stop(&mut decoder);
        stop(&mut audio);
        if let Some(reader) = reader.take() {
            let _ = reader.join();
        }
        match message {
            Message::Shutdown => break,
            Message::Stop => continue,
            Message::Start(request) => {
                let timestamp = format!("{:.6}", request.frame as f64 / FPS);
                let mut command = crate::models::video_media::tool("ffmpeg");
                command.args(["-v", "error"]);
                if request.playing {
                    command.arg("-re");
                }
                command
                    .args(["-ss", &timestamp, "-i"])
                    .arg(&request.path)
                    .args(["-map", "0:v:0", "-vf"])
                    .arg(format!(
                        "fps={FPS},scale={}:{},setsar=1",
                        request.dimensions.0, request.dimensions.1
                    ))
                    .args(["-pix_fmt", "bgra"]);
                if !request.playing {
                    command.args(["-frames:v", "1"]);
                }
                command
                    .args(["-f", "rawvideo", "pipe:1"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                match command.spawn() {
                    Ok(mut child) => {
                        let Some(mut stdout) = child.stdout.take() else {
                            continue;
                        };
                        let shared = output.clone();
                        let generation = request.generation;
                        reader = Some(thread::spawn(move || {
                            let mut frame = request.frame;
                            loop {
                                let mut bytes = vec![
                                    0;
                                    request.dimensions.0 as usize
                                        * request.dimensions.1 as usize
                                        * 4
                                ];
                                if stdout.read_exact(&mut bytes).is_err() {
                                    break;
                                }
                                let Some(shown) = shown(request.dimensions, bytes) else {
                                    break;
                                };
                                let Ok(mut out) = shared.lock() else {
                                    return;
                                };
                                if out.generation != generation {
                                    return;
                                }
                                out.frame = Some((frame, shown));
                                frame = frame.saturating_add(1);
                            }
                            if let Ok(mut out) = shared.lock()
                                && out.generation == generation
                            {
                                if frame == request.frame {
                                    out.error = Some("Could not decode a video frame".into());
                                }
                                out.finished = true;
                            }
                        }));
                        decoder = Some(child);
                        if request.playing {
                            match crate::models::video_media::tool("ffplay")
                                .args([
                                    "-v",
                                    "error",
                                    "-nodisp",
                                    "-autoexit",
                                    "-ss",
                                    &timestamp,
                                    "-vn",
                                ])
                                .arg(&request.path)
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .spawn()
                            {
                                Ok(child) => audio = Some(child),
                                Err(error) => {
                                    if let Ok(mut out) = output.lock()
                                        && out.generation == request.generation
                                    {
                                        out.error =
                                            Some(format!("Could not start audio player: {error}"));
                                    }
                                }
                            }
                        }
                    }
                    Err(error) => {
                        if let Ok(mut out) = output.lock()
                            && out.generation == request.generation
                        {
                            out.error = Some(format!("Could not start video decoder: {error}"));
                        }
                    }
                }
            }
        }
    }
    stop(&mut decoder);
    stop(&mut audio);
    if let Some(reader) = reader {
        let _ = reader.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_for_frame(player: &mut Player) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while player.needs_tick() && Instant::now() < deadline {
            player.tick();
            thread::sleep(Duration::from_millis(10));
        }
        player.tick();
        assert!(!player.needs_tick(), "decoder timed out");
        assert!(player.error().is_none(), "{:?}", player.error());
        assert!(player.shown.is_some());
    }

    #[test]
    fn a_held_picture_outlasts_a_cleared_player() {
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
    fn rapid_seek_keeps_latest_frame_and_clear_discards_it() {
        if crate::models::video_media::tool("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("proxy.mp4");
        let status = crate::models::video_media::tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=360x640:rate=30:duration=2",
                "-c:v",
                "mpeg4",
                "-y",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let mut player = Player::default();
        player.load(path, 60, &Aspect::Portrait);
        player.seek(5);
        player.seek(40);
        wait_for_frame(&mut player);
        assert_eq!(player.position(), 40);
        player.seek(15);
        player.clear();
        thread::sleep(Duration::from_millis(100));
        player.tick();
        assert_eq!(player.position(), 0);
        assert!(player.image().is_none());
        assert!(!player.needs_tick());
    }

    // Failure cases: a phone's portrait video is squeezed into a landscape box, a small one is
    // blown up, or an odd side breaks the encoder's rules.
    #[test]
    fn footage_keeps_its_shape_within_the_decoded_size() {
        assert_eq!(within(1920, 1080), (960, 540));
        assert_eq!(within(1080, 1920), (540, 960));
        assert_eq!(within(321, 181), (322, 182));
        assert_eq!(within(1, 1), (2, 2));
    }

    #[test]
    fn decodes_each_preview_aspect_at_its_native_dimensions() {
        if crate::models::video_media::tool("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        for (aspect, width, height) in [
            (Aspect::Portrait, 360_u32, 640_u32),
            (Aspect::Landscape, 640, 360),
            (Aspect::Square, 640, 640),
        ] {
            let path = directory.path().join(format!("{width}x{height}.mp4"));
            let source = format!("testsrc=size={width}x{height}:rate=30:duration=0.1");
            let status = crate::models::video_media::tool("ffmpeg")
                .args([
                    "-v", "error", "-f", "lavfi", "-i", &source, "-c:v", "mpeg4", "-y",
                ])
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
            let mut player = Player::default();
            player.load(path, 3, &aspect);
            wait_for_frame(&mut player);
            assert_eq!(
                player.shown.as_ref().unwrap().image.size(0),
                gpui::size(width.into(), height.into())
            );
        }
    }
}
