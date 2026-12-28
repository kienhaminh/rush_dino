//! Reduced pictures of the finished timeline, for the duration of a pointer drag only.
//! A single sequential pass keeps exact seeks and audio preparation off the mouse-move path.
use std::{
    io::Read as _,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, OnceLock},
    thread,
};

use super::{Shown, shown};

// Including the 96 x 96 stage light, each tier fits in 40 MiB even for square projects.
// Keep every frame for short edits. Bound both the sample count and resolution on long ones.
fn layout(frames: u64, (width, height): (u32, u32)) -> (u64, (u32, u32)) {
    let (side, square) = if frames <= 150 {
        (320, 240)
    } else {
        (192, 144)
    };
    let size = match width.cmp(&height) {
        std::cmp::Ordering::Greater => (side, side * 9 / 16),
        std::cmp::Ordering::Less => (side * 9 / 16, side),
        std::cmp::Ordering::Equal => (square, square),
    };
    (frames.div_ceil(340).max(1), size)
}

pub(super) struct Scrub {
    #[cfg(target_os = "macos")]
    pub(super) stills: Option<super::still::Stills>,
    step: u64,
    pictures: Arc<[OnceLock<Shown>]>,
}

impl Scrub {
    pub(super) fn new(path: PathBuf, frames: u64, dimensions: (u32, u32)) -> Self {
        #[cfg(target_os = "macos")]
        let stills = (frames > super::CACHE_FRAMES)
            .then(|| super::still::Stills::new(path.clone(), dimensions));
        let (step, size) = layout(frames, dimensions);
        let count = frames.div_ceil(step) as usize;
        let pictures: Arc<[_]> = (0..count).map(|_| OnceLock::new()).collect();
        let target = Arc::downgrade(&pictures);
        thread::spawn(move || {
            let (width, height) = size;
            let filter =
                format!("select='not(mod(n,{step}))',scale={width}:{height}:flags=fast_bilinear");
            // A missing or incomplete cache simply falls back to the normal seek path.
            let Ok(mut child) = crate::models::video_media::tool("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-nostdin",
                    "-threads",
                    "2",
                    "-filter_threads",
                    "1",
                    "-i",
                ])
                .arg(path)
                .args([
                    "-map",
                    "0:v:0",
                    "-vf",
                    &filter,
                    "-fps_mode",
                    "passthrough",
                    "-pix_fmt",
                    "bgra",
                    "-threads",
                    "1",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            let mut stream = child.stdout.take().expect("piped scrub frames");
            for index in 0..count {
                let mut bytes = vec![0; (width * height * 4) as usize];
                if stream.read_exact(&mut bytes).is_err() {
                    break;
                }
                // Neither a closed editor nor an edit to the timeline keeps the old pass alive.
                let Some(slots) = target.upgrade() else { break };
                let Some(picture) = shown(size, bytes) else {
                    break;
                };
                let _ = slots[index].set(picture);
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        Self {
            #[cfg(target_os = "macos")]
            stills,
            step,
            pictures,
        }
    }

    pub(super) fn get(&self, frame: u64) -> Option<Shown> {
        self.pictures
            .get((frame / self.step) as usize)?
            .get()
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_and_aspect_are_bounded_even_for_long_timelines() {
        for length in [1, 150, 151, 340, 341, 108_000, u64::MAX] {
            for (w, h) in [(640, 360), (360, 640), (640, 640)] {
                let (step, (sw, sh)) = layout(length, (w, h));
                assert_eq!(w * sh, h * sw);
                let bytes = length.div_ceil(step) * u64::from(sw * sh + 96 * 96) * 4;
                assert!(bytes <= 40 * 1024 * 1024);
                if length <= 340 {
                    assert_eq!(step, 1);
                }
            }
        }
    }
}
