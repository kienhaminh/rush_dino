//! Retouched clips: each one is decoded, its faces are found and changed, and the result goes to
//! a file the composition reads in place of the clip's own picture.
use std::{
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, sync_channel},
    },
    thread,
    time::{Duration, SystemTime},
};

use rushdino_retouch::{Area, Face, Frame, follow, retouch};
use rushdino_video::{Aspect, Clip, Project, Retouch};
use serde_json::Value;

use super::{FPS, MEDIA_FORMATS, framing, tool, turned};

const CANCELLED: &str = "Render cancelled";
/// How many clips' faces are remembered, so another setting or an export does not look again.
const REMEMBERED: usize = 32;

/// A clip on its way into the composition.
pub(super) struct Shot<'a> {
    clip: &'a Clip,
    source: PathBuf,
    aspect: &'a Aspect,
    fill: bool,
    width: usize,
    height: usize,
    /// Where the picture is between the bars.
    area: Area,
}

/// Which frames faces were found in. The same clip in another shape is another picture.
#[derive(PartialEq)]
struct Seen {
    source: PathBuf,
    length: u64,
    modified: Option<SystemTime>,
    speed: f64,
    aspect: Aspect,
    fill: bool,
}

struct Found {
    seen: Seen,
    source_us: u64,
    frames: Vec<Vec<Face>>,
}

static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

fn found() -> std::sync::MutexGuard<'static, Vec<Found>> {
    FOUND.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A media tool that stops when it is no longer wanted.
struct Running(Child);

impl Running {
    fn start(command: &mut Command) -> Result<Self, String> {
        command
            .spawn()
            .map(Self)
            .map_err(|e| format!("Could not start ffmpeg: {e}"))
    }

    fn finish(mut self, log: &Path) -> Result<(), String> {
        let status = self.0.wait().map_err(|e| e.to_string())?;
        if status.success() {
            return Ok(());
        }
        let detail = fs::read_to_string(log).unwrap_or_default();
        Err(format!("Retouch failed: {}", detail.trim()))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn workers() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 12))
}

impl<'a> Shot<'a> {
    pub(super) fn new(
        project: &'a Project,
        clip: &'a Clip,
        source: &Path,
        info: &Value,
        (width, height): (u32, u32),
    ) -> Result<Self, String> {
        let (width, height) = (width as usize, height as usize);
        Ok(Self {
            clip,
            source: fs::canonicalize(source).map_err(|e| format!("Could not open source: {e}"))?,
            aspect: &project.aspect,
            fill: project.fill_frame,
            width,
            height,
            area: if project.fill_frame {
                Area {
                    x: 0,
                    y: 0,
                    width,
                    height,
                }
            } else {
                between_bars(info, width, height).ok_or("Video has no usable size")?
            },
        })
    }

    fn seen(&self) -> Result<Seen, String> {
        let meta = self.source.metadata().map_err(|e| e.to_string())?;
        Ok(Seen {
            source: self.source.clone(),
            length: meta.len(),
            modified: meta.modified().ok(),
            speed: self.clip.speed,
            aspect: self.aspect.clone(),
            fill: self.fill,
        })
    }

    /// Reads `count` frames of the clip, from `first`, as raw pixels. They are the frames the
    /// composition would take from the source itself.
    fn decode(
        &self,
        (first, count): (u64, u64),
        (width, height): (usize, usize),
        format: &str,
        log: &Path,
    ) -> Result<Command, String> {
        let speed = self.clip.speed;
        let start = self.clip.source_us as f64 / 1e6 + first as f64 / FPS * speed;
        let duration = count as f64 / FPS;
        let framing = framing(self.fill, width as u32, height as u32);
        let log = fs::File::create(log).map_err(|e| e.to_string())?;
        let mut command = tool("ffmpeg");
        let timing = if count == 1 {
            command.arg("-noaccurate_seek");
            super::sample_frame(speed)
        } else {
            format!(
                "trim=start=0:end={:.9},setpts=(PTS-STARTPTS)/{speed:.9},fps=30",
                duration * speed
            )
        };
        command
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
            .arg(format!("{start:.9}"))
            .args(["-protocol_whitelist", "file,pipe", "-format_whitelist"])
            .args([MEDIA_FORMATS, "-i"])
            .arg(&self.source)
            .arg("-filter_complex")
            .arg(format!(
                "[0:v]{timing},{framing},setsar=1,{format},tpad=stop_mode=clone:stop_duration={duration:.9},trim=end_frame={count}[out]"
            ))
            .args(["-map", "[out]", "-f", "rawvideo", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log));
        Ok(command)
    }

    /// The faces in `count` frames from `first`, when they were looked at before.
    fn remembered(&self, first: u64, count: u64) -> Option<Vec<Vec<Face>>> {
        let seen = self.seen().ok()?;
        let step = 1e6 / FPS * self.clip.speed;
        found().iter().find_map(|found| {
            // A trimmed or split clip shows frames that were already looked at.
            let from = (self.clip.source_us as f64 - found.source_us as f64) / step + first as f64;
            let at = from.round();
            if found.seen != seen || at < 0.0 || (from - at).abs() > 0.05 {
                return None;
            }
            let at = at as usize;
            Some(found.frames.get(at..at + count as usize)?.to_vec())
        })
    }

    fn faces(&self, temp: &Path, cancel: &AtomicBool) -> Result<Vec<Vec<Face>>, String> {
        if let Some(faces) = self.remembered(0, self.clip.frames) {
            return Ok(faces);
        }
        // Taken before, so a source that changes meanwhile is looked at again.
        let seen = self.seen()?;
        let frames = follow(&self.look(0, self.clip.frames, temp, cancel)?);
        // One frame is quick to look at again, and would push out a clip that is not.
        if self.clip.frames == 1 {
            return Ok(frames);
        }
        let mut all = found();
        if all.len() >= REMEMBERED {
            all.remove(0);
        }
        all.push(Found {
            seen,
            source_us: self.clip.source_us,
            frames: frames.clone(),
        });
        Ok(frames)
    }

    /// Finds the faces frame by frame, on copies of one size whatever the output is.
    fn look(
        &self,
        first: u64,
        count: u64,
        temp: &Path,
        cancel: &AtomicBool,
    ) -> Result<Vec<Vec<Face>>, String> {
        const LONG_SIDE: usize = 960;
        let long = self.width.max(self.height);
        let side = |n: usize| (n * LONG_SIDE / long).next_multiple_of(2);
        let (width, height) = (side(self.width), side(self.height));
        let log = temp.join("faces.log");
        let command = self.decode((first, count), (width, height), "format=bgra", &log)?;
        let mut faces = Vec::with_capacity(count as usize);
        batches(
            command,
            width * height * 4,
            count,
            &log,
            cancel,
            |mut batch| {
                let mut results = vec![Ok(Vec::new()); batch.len()];
                thread::scope(|scope| {
                    for (frame, result) in batch.iter_mut().zip(&mut results) {
                        scope.spawn(move || *result = rushdino_retouch::find(frame, width, height));
                    }
                });
                for found in results {
                    faces.push(found?);
                }
                Ok(())
            },
        )?;
        Ok(faces)
    }

    /// Writes the retouched picture of the clip to `output`. `false` when it has no face, and
    /// then there is nothing to write.
    pub(super) fn retouch(
        &self,
        output: &Path,
        temp: &Path,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        let faces = self.faces(temp, cancel)?;
        if faces.iter().all(Vec::is_empty) {
            return Ok(false);
        }
        let (width, height, area) = (self.width, self.height, self.area);
        let bytes = Frame::bytes(width, height);
        let count = self.clip.frames;
        let log = temp.join("retouch.log");
        let decoder = self.decode((0, count), (width, height), PLANAR, &log)?;
        let encoder_log = temp.join("retouched.log");
        let mut encoder = Running::start(
            tool("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
                .args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-r", "30"])
                .args(["-s", &format!("{width}x{height}"), "-i", "pipe:0"])
                // Read once and thrown away, so it is quick to write and close to lossless.
                .args(["-c:v", "libx264", "-preset", "ultrafast", "-crf", "12"])
                .arg(output)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::from(
                    fs::File::create(&encoder_log).map_err(|e| e.to_string())?,
                )),
        )?;
        let mut input = encoder.0.stdin.take().ok_or("Could not write the clip")?;
        let mut now = 0;
        let done = thread::scope(|scope| {
            let (send, receive) = sync_channel::<Vec<u8>>(workers());
            scope.spawn(move || {
                for frame in receive {
                    if input.write_all(&frame).is_err() {
                        break;
                    }
                }
            });
            batches(decoder, bytes, count, &log, cancel, |mut batch| {
                thread::scope(|scope| {
                    for (frame, faces) in batch.iter_mut().zip(&faces[now..]) {
                        scope.spawn(move || {
                            if let Some(mut frame) = Frame::new(frame, width, height, area) {
                                retouch(&mut frame, faces, &self.clip.retouch);
                            }
                        });
                    }
                });
                now += batch.len();
                // The encoder says what went wrong when it stops reading.
                for frame in batch {
                    if send.send(frame).is_err() {
                        break;
                    }
                }
                Ok(())
            })
        });
        done?;
        encoder.finish(&encoder_log)?;
        Ok(true)
    }
}

/// One frame of a clip, to show what a setting does while the preview is still the old one.
pub(crate) struct Still {
    pixels: Vec<u8>,
    faces: Vec<Face>,
    width: usize,
    height: usize,
    area: Area,
}

impl Still {
    /// Reads a frame of a clip, counted from the clip's start, at the size of the preview.
    pub(crate) fn open(
        project: &Project,
        clip: usize,
        frame: u64,
        source: &Path,
    ) -> Result<Self, String> {
        let clip = project.clips.get(clip).ok_or("The clip is gone")?;
        let info = super::metadata(source)?;
        let size = super::preview_size(&project.aspect);
        let shot = Shot::new(project, clip, source, &info, size)?;
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let never = AtomicBool::new(false);
        let (width, height, area) = (shot.width, shot.height, shot.area);
        let log = temp.path().join("still.log");
        let decoder = shot.decode((frame, 1), (width, height), PLANAR, &log)?;
        let mut pixels = Vec::new();
        batches(
            decoder,
            Frame::bytes(width, height),
            1,
            &log,
            &never,
            |frames| {
                pixels = frames.concat();
                Ok(())
            },
        )?;
        let faces = match shot.remembered(frame, 1) {
            Some(faces) => faces,
            None => shot.look(frame, 1, temp.path(), &never)?,
        };
        Ok(Self {
            pixels,
            faces: faces.concat(),
            width,
            height,
            area,
        })
    }

    fn with(&self, look: &Retouch) -> Vec<u8> {
        let mut pixels = self.pixels.clone();
        if let Some(mut frame) = Frame::new(&mut pixels, self.width, self.height, self.area) {
            retouch(&mut frame, &self.faces, look);
        }
        pixels
    }

    /// `shown` is this frame as the preview has it, retouched with `before`: blue, green, red
    /// and a fourth byte for each pixel. The answer has `after` in its place, and keeps the
    /// color grade, the captions and the pictures the preview put over the clip.
    pub(crate) fn redo(&self, shown: &[u8], before: &Retouch, after: &Retouch) -> Vec<u8> {
        let (old, new) = (self.with(before), self.with(after));
        let mut picture = shown.to_vec();
        let (luma, half) = (self.width * self.height, self.width / 2);
        let quarter = half * (self.height / 2);
        let change = |at: usize| f32::from(new[at]) - f32::from(old[at]);
        let pixels = picture.as_chunks_mut::<4>().0;
        for (at, pixel) in pixels.iter_mut().enumerate().take(luma) {
            let (x, y) = (at % self.width, at / self.width);
            let color = luma + (y / 2) * half + x / 2;
            let (y, u, v) = (change(at), change(color), change(color + quarter));
            if (y, u, v) == (0.0, 0.0, 0.0) {
                continue;
            }
            let light = 1.164 * y;
            for (value, change) in pixel.iter_mut().zip([
                light + 2.112 * u,
                light - 0.213 * u - 0.533 * v,
                light + 1.793 * v,
            ]) {
                *value = (f32::from(*value) + change).round().clamp(0.0, 255.0) as u8;
            }
        }
        picture
    }
}

/// Where the picture is in a frame it does not fill, the way the `scale` and `pad` filters of
/// `framing` put it.
fn between_bars(info: &Value, width: usize, height: usize) -> Option<Area> {
    let video = info["streams"]
        .as_array()?
        .iter()
        .find(|s| s["codec_type"] == "video")?;
    let side = |name: &str| video[name].as_u64().filter(|n| *n > 0);
    let (mut wide, mut tall) = (side("width")?, side("height")?);
    if turned(video) {
        (wide, tall) = (tall, wide);
    }
    let fit = |side: usize, by: u64, of: u64, most: usize| {
        // Even, as `force_divisible_by=2` asks: the filter rounds to the nearest pair of pixels.
        (((side as u64 * by + of) / (of * 2)) * 2).min(most as u64) as usize
    };
    let (w, h) = (
        fit(height, wide, tall, width),
        fit(width, tall, wide, height),
    );
    Some(Area {
        x: (width - w) / 2,
        y: (height - h) / 2,
        width: w,
        height: h,
    })
}

/// What the retouch works on. A source with the full range of a computer screen is brought to
/// that of video.
const PLANAR: &str = "scale=out_range=tv,format=yuv420p";

/// Runs a decoder and hands over its frames, as many at a time as there are cores.
fn batches(
    mut command: Command,
    bytes: usize,
    count: u64,
    log: &Path,
    cancel: &AtomicBool,
    mut each: impl FnMut(Vec<Vec<u8>>) -> Result<(), String>,
) -> Result<(), String> {
    let mut decoder = Running::start(&mut command)?;
    let mut pixels = decoder.0.stdout.take().ok_or("Could not read the clip")?;
    let (send, receive) = sync_channel::<Vec<u8>>(workers());
    thread::scope(|scope| {
        scope.spawn(move || {
            for _ in 0..count {
                let mut frame = vec![0; bytes];
                if pixels.read_exact(&mut frame).is_err() || send.send(frame).is_err() {
                    break;
                }
            }
        });
        // Dropped before the thread above is waited for, so it never waits on a full queue.
        let receive = receive;
        let decoder = decoder;
        let mut left = count as usize;
        while left > 0 {
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED.into());
            }
            let first = match receive.recv_timeout(Duration::from_millis(50)) {
                Ok(frame) => frame,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    decoder.finish(log)?;
                    return Err("Retouch failed: the clip ended early".into());
                }
            };
            let mut batch = vec![first];
            while batch.len() < workers().min(left) {
                match receive.recv() {
                    Ok(frame) => batch.push(frame),
                    Err(_) => break,
                }
            }
            left -= batch.len();
            each(batch)?;
        }
        Ok(())
    })
}

/// Filters that give a retouched picture the color space of its source, which raw frames lose.
/// Only names that `setparams` and ffprobe share.
pub(super) fn colors(info: &Value) -> String {
    const PRIMARIES: &[&str] = &[
        "bt709",
        "bt470bg",
        "smpte170m",
        "smpte240m",
        "bt2020",
        "smpte432",
    ];
    const TRANSFERS: &[&str] = &[
        "bt709",
        "smpte170m",
        "smpte240m",
        "iec61966-2-1",
        "bt2020-10",
        "bt2020-12",
        "smpte2084",
        "arib-std-b67",
    ];
    const SPACES: &[&str] = &["bt709", "bt470bg", "smpte170m", "smpte240m", "bt2020nc"];
    let video = info["streams"]
        .as_array()
        .and_then(|streams| streams.iter().find(|s| s["codec_type"] == "video"));
    let mut filter = "setparams=range=tv".to_owned();
    for (option, name, known) in [
        ("color_primaries", "color_primaries", PRIMARIES),
        ("color_trc", "color_transfer", TRANSFERS),
        ("colorspace", "color_space", SPACES),
    ] {
        let value = video.and_then(|video| video[name].as_str());
        if let Some(value) = value.filter(|value| known.contains(value)) {
            filter.push_str(&format!(":{option}={value}"));
        }
    }
    filter
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::collections::HashMap;

    use rushdino_retouch::sample::{Pose, paint};
    use rushdino_video::{Edit, RetouchTool};

    use super::super::{metadata, probe, render};
    use super::*;

    const FRAMES: u64 = 45;

    /// A painted face that moves to the right, or an empty wall.
    fn film(path: &Path, (width, height): (usize, usize), face: bool, more: &[&str]) {
        let mut child = tool("ffmpeg")
            .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24"])
            .args([
                "-s",
                &format!("{width}x{height}"),
                "-r",
                "30",
                "-i",
                "pipe:0",
            ])
            .args(["-c:v", "libx264", "-crf", "8", "-pix_fmt", "yuv420p"])
            .args(more)
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        for i in 0..FRAMES {
            let picture = if face {
                let pose = Pose {
                    x: 0.42 + 0.003 * i as f32,
                    ..Pose::default()
                };
                paint(width, height, pose)
            } else {
                vec![150; width * height * 3]
            };
            input.write_all(&picture).unwrap();
        }
        drop(input);
        assert!(child.wait().unwrap().success());
    }

    fn cut(clips: usize) -> Project {
        let mut project = Project::new("Faces");
        for _ in 0..clips {
            project
                .apply(Edit::Append {
                    path: "face.mp4".into(),
                    duration_us: FRAMES * 1_000_000 / 30,
                })
                .unwrap();
        }
        project
    }

    fn set(project: &mut Project, index: usize, retouch: Retouch) {
        project.apply(Edit::SetRetouch { index, retouch }).unwrap();
    }

    /// The brightness of every frame of a preview.
    fn frames(path: &Path) -> Vec<Vec<u8>> {
        let output = tool("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
            .output()
            .unwrap();
        assert!(output.status.success());
        output
            .stdout
            .chunks(360 * 640)
            .map(<[u8]>::to_vec)
            .collect()
    }

    /// The mean difference in some rows.
    fn apart(a: &[u8], b: &[u8], rows: std::ops::Range<usize>) -> f64 {
        let pixels = rows.start * 360..rows.end * 360;
        let sum: u64 = a[pixels.clone()]
            .iter()
            .zip(&b[pixels.clone()])
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        sum as f64 / pixels.len() as f64
    }

    fn go(project: &Project, source: &Path, output: &Path) -> Vec<String> {
        let sources = HashMap::from([("face.mp4".to_owned(), source.to_owned())]);
        render(project, &sources, output, true, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn a_retouched_clip_changes_only_its_faces_and_stays_in_step() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("face.mp4");
        film(
            &source,
            (540, 960),
            true,
            &[
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
            ],
        );
        let mut project = cut(2);
        // An input between the clips and the retouched pictures.
        project
            .apply(Edit::AddOverlay {
                path: "face.mp4".into(),
                start: 0,
                end: 10,
            })
            .unwrap();
        let plain = dir.path().join("plain.mp4");
        assert!(go(&project, &source, &plain).is_empty());
        let look = Retouch::default()
            .with(RetouchTool::Slim, 50.0)
            .with(RetouchTool::Brighten, 100.0);
        set(&mut project, 1, look);
        let done = dir.path().join("done.mp4");
        assert!(go(&project, &source, &done).is_empty());

        let (plain_frames, done_frames) = (frames(&plain), frames(&done));
        assert_eq!(done_frames.len(), 2 * FRAMES as usize);
        for (i, (before, after)) in plain_frames.iter().zip(&done_frames).enumerate() {
            // The hair moves with the head, so a frame too early or too late would show.
            assert!(apart(before, after, 80..160) < 1.5, "frame {i}");
            assert!(apart(before, after, 520..640) < 1.5, "frame {i}");
            let face = apart(before, after, 220..420);
            if i < FRAMES as usize {
                assert!(face < 1.5, "frame {i}: {face}");
            } else {
                assert!(face > 4.0, "frame {i}: {face}");
            }
        }
        // The composition treats both pictures of the clip as the same colors.
        let streams = |path: &Path| metadata(path).unwrap()["streams"][0].clone();
        assert_eq!(
            streams(&done)["color_space"],
            streams(&plain)["color_space"]
        );
        assert!(colors(&metadata(&source).unwrap()).ends_with(":colorspace=bt709"));
    }

    #[test]
    fn colors_name_only_what_is_known() {
        let info = serde_json::json!({"streams": [
            {"codec_type": "audio"},
            {
                "codec_type": "video",
                "color_primaries": "bt2020",
                "color_transfer": "arib-std-b67",
                "color_space": "gbr,drawtext=x"
            },
        ]});
        assert_eq!(
            colors(&info),
            "setparams=range=tv:color_primaries=bt2020:color_trc=arib-std-b67"
        );
    }

    #[test]
    fn a_still_shows_a_setting_on_the_picture_of_the_preview() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("face.mp4");
        film(&source, (540, 960), true, &[]);
        let mut project = cut(1);
        let still = Still::open(&project, 0, 20, &source).unwrap();
        let picture = |project: &Project, name: &str| {
            let output = dir.path().join(name);
            go(project, &source, &output);
            let decoded = tool("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(&output)
                .args(["-vf", "trim=start_frame=20,setpts=PTS-STARTPTS"])
                .args(["-frames:v", "1"])
                .args(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"])
                .output()
                .unwrap();
            assert_eq!(decoded.stdout.len(), 360 * 640 * 4);
            decoded.stdout
        };
        let off = Retouch::default();
        let look = off
            .with(RetouchTool::Slim, 50.0)
            .with(RetouchTool::Brighten, 80.0);
        let before = picture(&project, "before.mp4");
        assert_eq!(still.redo(&before, &off, &off), before);
        set(&mut project, 0, look);
        let after = picture(&project, "after.mp4");
        let shown = still.redo(&before, &off, &look);
        let apart = |a: &[u8], b: &[u8]| {
            let face = 220 * 360 * 4..420 * 360 * 4;
            let sum: u64 = a[face.clone()]
                .iter()
                .zip(&b[face.clone()])
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            sum as f64 / face.len() as f64
        };
        let (moved, left) = (apart(&before, &after), apart(&shown, &after));
        assert!(moved > 3.0 && left < moved / 3.0, "{moved} {left}");
    }

    #[test]
    fn faces_are_looked_for_once() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("face.mp4");
        film(&source, (540, 960), true, &[]);
        let mut project = cut(1);
        set(&mut project, 0, Retouch::NATURAL);
        let info = metadata(&source).unwrap();
        let known = |project: &Project, index: usize, size| {
            let clip = &project.clips[index];
            Shot::new(project, clip, &source, &info, size)
                .unwrap()
                .remembered(0, clip.frames)
        };
        assert!(known(&project, 0, (360, 640)).is_none());
        go(&project, &source, &dir.path().join("preview.mp4"));
        let faces = known(&project, 0, (1080, 1920)).unwrap();
        assert_eq!(faces.len() as u64, FRAMES);
        assert!(faces.iter().all(|faces| faces.len() == 1));

        project.apply(Edit::Split { at: 20 }).unwrap();
        assert_eq!(known(&project, 0, (360, 640)).unwrap(), faces[..20]);
        assert_eq!(known(&project, 1, (360, 640)).unwrap(), faces[20..]);
        let mut faster = project.clone();
        faster
            .apply(Edit::Speed {
                index: 1,
                speed: 1.5,
            })
            .unwrap();
        assert!(known(&faster, 1, (360, 640)).is_none());
        project.apply(Edit::SetFillFrame { fill: true }).unwrap();
        assert!(known(&project, 0, (360, 640)).is_none());
    }

    #[test]
    fn a_clip_without_a_face_plays_as_filmed_and_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("face.mp4");
        film(&source, (320, 240), false, &[]);
        let mut project = cut(1);
        set(&mut project, 0, Retouch::NATURAL);
        let output = dir.path().join("out.mp4");
        assert_eq!(
            go(&project, &source, &output),
            [project.clips[0].id.clone()]
        );
        assert!(probe(&output).unwrap() > 1_400_000);
    }

    #[test]
    fn a_full_range_source_keeps_its_brightness() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("face.mp4");
        let more = [
            "-vf",
            "scale=out_range=pc,format=yuvj420p",
            "-color_range",
            "pc",
        ];
        film(&source, (540, 960), true, &more);
        let mut project = cut(1);
        let rgb = |path: &Path| {
            let output = tool("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(path)
                .args(["-vf", "scale=1:1:flags=area", "-frames:v", "1"])
                .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
                .output()
                .unwrap();
            output.stdout
        };
        let plain = dir.path().join("plain.mp4");
        go(&project, &source, &plain);
        set(
            &mut project,
            0,
            Retouch::default().with(RetouchTool::WhiteTeeth, 1.0),
        );
        let done = dir.path().join("done.mp4");
        go(&project, &source, &done);
        let (plain, done) = (rgb(&plain), rgb(&done));
        assert!(
            plain.iter().zip(&done).all(|(a, b)| a.abs_diff(*b) <= 3),
            "{plain:?} {done:?}"
        );
    }

    #[test]
    fn a_cancelled_retouch_stops() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("face.mp4");
        film(&source, (540, 960), true, &[]);
        let mut project = cut(1);
        set(&mut project, 0, Retouch::NATURAL);
        let info = metadata(&source).unwrap();
        let shot = Shot::new(&project, &project.clips[0], &source, &info, (360, 640)).unwrap();
        let output = dir.path().join("out.mp4");
        let result = shot.retouch(&output, dir.path(), &AtomicBool::new(true));
        assert_eq!(result.unwrap_err(), CANCELLED);
        assert!(!output.exists());
    }

    #[test]
    fn the_picture_is_where_the_filters_put_it() {
        for (width, height) in [
            (1920, 1080),
            (1080, 1920),
            (853, 480),
            (1000, 563),
            (641, 361),
            (100, 99),
        ] {
            for (w, h) in [(360, 640), (640, 360), (1080, 1080), (1080, 1920)] {
                let output = tool("ffmpeg")
                    .args(["-v", "error", "-f", "lavfi", "-i"])
                    .arg(format!(
                        "color=white:s={width}x{height}:r=30:d=0.1,format=yuv444p"
                    ))
                    .arg("-vf")
                    .arg(format!("{},format=gray", framing(false, w, h)))
                    .args(["-frames:v", "1", "-f", "rawvideo", "pipe:1"])
                    .output()
                    .unwrap();
                let (wide, tall) = (w as usize, h as usize);
                assert_eq!(output.stdout.len(), wide * tall);
                let lit = |x: usize, y: usize| output.stdout[y * wide + x] > 128;
                let across: Vec<usize> = (0..wide).filter(|x| lit(*x, tall / 2)).collect();
                let down: Vec<usize> = (0..tall).filter(|y| lit(wide / 2, *y)).collect();
                let info = serde_json::json!({"streams": [
                    {"codec_type": "video", "width": width, "height": height}
                ]});
                let area = between_bars(&info, wide, tall).unwrap();
                let real = Area {
                    x: across[0],
                    y: down[0],
                    width: across.len(),
                    height: down.len(),
                };
                assert_eq!(area, real, "{width}x{height} in {w}x{h}");
            }
        }
    }
}
