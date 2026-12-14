//! A bounded, disposable proxy player. Decoding and process management stay off the UI thread.
use std::{
    io::Read as _,
    path::PathBuf,
    process::{Child, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
};

use gpui::{
    AnyElement, ImageSource, IntoElement as _, ObjectFit, RenderImage, Styled as _,
    StyledImage as _, img,
};
use rushdino_video::Aspect;

const FPS: f64 = 30.0;

fn dimensions(aspect: &Aspect) -> (u32, u32) {
    match aspect {
        Aspect::Portrait => (360, 640),
        Aspect::Landscape => (640, 360),
        Aspect::Square => (640, 640),
    }
}

#[derive(Default)]
struct Output {
    generation: u64,
    frame: Option<(u64, Vec<u8>)>,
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
    worker: Option<Worker>,
    path: Option<PathBuf>,
    frames: u64,
    dimensions: (u32, u32),
    position: u64,
    playing: bool,
    generation: u64,
    pending: bool,
    image: Option<Arc<RenderImage>>,
    error: Option<String>,
}

impl Player {
    pub(super) fn load(&mut self, path: PathBuf, frames: u64, aspect: &Aspect) {
        self.clear();
        self.path = Some(path);
        self.frames = frames;
        self.dimensions = dimensions(aspect);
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
        self.image = None;
        self.error = None;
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
        self.request();
    }

    fn request(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        self.pending = true;
        self.image = None;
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
        let Ok(mut output) = worker.output.lock() else {
            return;
        };
        if output.generation != self.generation {
            return;
        }
        if let Some((frame, bytes)) = output.frame.take()
            && let Some(buffer) =
                image::RgbaImage::from_raw(self.dimensions.0, self.dimensions.1, bytes)
        {
            self.position = frame.min(self.frames.saturating_sub(1));
            self.image = Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])));
            self.pending = false;
        }
        if let Some(error) = output.error.take() {
            self.error = Some(error);
            self.playing = false;
            self.pending = false;
            let _ = worker.sender.send(Message::Stop);
        }
        if output.finished {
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
    pub(super) fn image(&self) -> Option<AnyElement> {
        self.image.as_ref().map(|image| {
            img(ImageSource::Render(image.clone()))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        })
    }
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
                        "scale={}:{}",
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
                                let Ok(mut out) = shared.lock() else {
                                    return;
                                };
                                if out.generation != generation {
                                    return;
                                }
                                out.frame = Some((frame, bytes));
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
        assert!(player.image.is_some());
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
                player.image.as_ref().unwrap().size(0),
                gpui::size(width.into(), height.into())
            );
        }
    }
}
