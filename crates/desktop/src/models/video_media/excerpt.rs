//! Parts of a video taken out for a bot that asks about it: frames laid out on one picture, a
//! stretch of its sound small enough to send, or the whole sound as a file of its own.
use std::{
    collections::HashMap,
    fs,
    io::Seek,
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder};
use rushdino_video::{Clip, Project};

use super::{
    MEDIA_FORMATS, SOUND_FORMATS, Target, VIDEO_FORMATS, audio_duration, clip_audio, compose,
    export_size, has_audio, metadata_as, tool, video_seconds,
};

const STOPPED: &str = "This took too long and was stopped";
/// Upper limit for each inspection request, including the raw frames on disk.
pub(crate) const MAX_FRAMES: u32 = 12;
/// The longest side of the picture frames are laid out on: what a model is shown at most.
const SHEET_SIDE: u32 = 1600;
const GAP: u32 = 8;
const BEHIND: Rgb<u8> = Rgb([32, 32, 32]);
/// Frames read at the same time.
const AT_ONCE: usize = 4;
/// Audio sample rate used by the export before encoding.
pub(crate) const SAMPLE_RATE: u64 = 48_000;

/// Frames side by side, left to right and top to bottom.
pub(crate) struct Sheet {
    pub jpeg: Vec<u8>,
    pub columns: u32,
    /// Whether a frame that should be retouched shows no face, for each frame of a project.
    pub faceless: Vec<bool>,
}

/// Whether the file has sound, and how long that sound is.
pub(crate) fn sound_length(path: &Path) -> Result<Option<f64>, String> {
    Ok(audio_duration(&metadata_as(path, SOUND_FORMATS)?))
}

fn frame_count(count: usize) -> Result<u32, String> {
    if !(1..=MAX_FRAMES as usize).contains(&count) {
        return Err(format!("Ask for between 1 and {MAX_FRAMES} frames"));
    }
    Ok(count as u32)
}

/// The frames a video file shows at these seconds.
pub(crate) fn frames(
    path: &Path,
    (width, height): (u32, u32),
    at: &[f64],
    max_bytes: usize,
    cancel: &AtomicBool,
) -> Result<Sheet, String> {
    let (columns, size) = layout(frame_count(at.len())?, width, height);
    let mut pictures = Vec::with_capacity(at.len());
    for some in at.chunks(AT_ONCE) {
        if cancel.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let read: Vec<_> = thread::scope(|scope| {
            let running: Vec<_> = some
                .iter()
                .map(|&at| scope.spawn(move || frame(path, at, size, cancel)))
                .collect();
            running
                .into_iter()
                .map(|one| {
                    one.join()
                        .map_err(|_| "Could not read a frame".to_owned())?
                })
                .collect()
        });
        for picture in read {
            pictures.push(picture?);
        }
    }
    sheet(
        pictures.iter().map(Vec::as_slice),
        columns,
        size,
        max_bytes,
        cancel,
    )
}

/// The frames of [`Project::stills`], the way an export has them.
pub(crate) fn project_frames(
    stills: &Project,
    sources: &HashMap<String, PathBuf>,
    max_bytes: usize,
    cancel: &AtomicBool,
) -> Result<Sheet, String> {
    let count = frame_count(stills.clips.len())?;
    if stills.clips.iter().any(|clip| clip.frames != 1) {
        return Err("Expected a single frame per clip".into());
    }
    let (full_width, full_height) = export_size(&stills.aspect);
    let (columns, (width, height)) = layout(count, full_width, full_height);
    let rendered = compose(stills, sources, Target::Sheet { width, height }, cancel)?;
    let pictures = rendered.pixels.chunks_exact((width * height * 3) as usize);
    Ok(Sheet {
        faceless: stills
            .clips
            .iter()
            .map(|clip| rendered.faceless.contains(&clip.id))
            .collect(),
        ..sheet(pictures, columns, (width, height), max_bytes, cancel)?
    })
}

/// One stretch of sound as a small MP3 of one channel, clear enough for speech.
pub(crate) fn speech(
    path: &Path,
    from: f64,
    seconds: f64,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let output = dir.path().join("speech.mp3");
    let mut command = tool("ffmpeg");
    command
        .args(["-v", "error", "-nostdin", "-ss", &format!("{from:.3}")])
        .args(["-t", &format!("{seconds:.3}")])
        .args(["-protocol_whitelist", "file,pipe", "-format_whitelist"])
        .args([SOUND_FORMATS, "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-map_metadata", "-1"])
        .args(["-ac", "1", "-ar", "24000", "-b:a", "48k"])
        .arg(&output);
    run(&mut command, &dir.path().join("log"), cancel)?;
    fs::read(&output).map_err(|e| e.to_string())
}

/// Pass the verified regular file as seekable stdin, even when the movie index is at the end.
/// FFmpeg's fd: protocol duplicates that descriptor. Clones share a cursor, so rewind each time.
fn source(command: &mut Command, mut file: &fs::File) -> Result<(), String> {
    file.rewind()
        .map_err(|_| "Could not seek the source video")?;
    command
        .args([
            "-protocol_whitelist",
            "fd",
            "-format_whitelist",
            VIDEO_FORMATS,
            "-i",
            "fd:",
        ])
        .stdin(
            file.try_clone()
                .map_err(|_| "Could not open the source video")?,
        )
        .stderr(Stdio::null());
    Ok(())
}

/// Render the audio chain at each cut before trimming to the listening window. Join raw
/// samples and encode once, so MP3 encoder delay and padding never appear at joins.
pub(crate) fn project_speech(
    parts: &[(&Clip, Range<u64>)],
    files: &HashMap<&str, fs::File>,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let failed = "Could not prepare the sound preview";
    let dir = tempfile::tempdir().map_err(|_| failed)?;
    let probe = dir.path().join("probe.json");
    let mut durations = HashMap::new();
    for (&name, file) in files {
        let mut command = tool("ffprobe");
        command
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration:stream=codec_type,duration",
                "-of",
                "json",
            ])
            .stdout(fs::File::create(&probe).map_err(|_| failed)?);
        source(&mut command, file)?;
        if !wait(&mut command, cancel)?.success()
            || fs::metadata(&probe).map_err(|_| failed)?.len() > 1024 * 1024
        {
            return Err(
                "Could not inspect a source video. Use FFmpeg and ffprobe with fd: support".into(),
            );
        }
        let info =
            serde_json::from_slice(&fs::read(&probe).map_err(|_| failed)?).map_err(|_| failed)?;
        if !has_audio(&info) {
            return Err("A source video has no sound".into());
        }
        durations.insert(name, video_seconds(&info)?);
    }
    let pcm = dir.path().join("sound.f32");
    let joined = fs::File::create(&pcm).map_err(|_| failed)?;
    let mut samples = 0u64;
    for (clip, span) in parts {
        let name = clip.path.as_str();
        let start = clip.source_us as f64 / 1e6;
        if start + super::seconds(clip.frames) > durations[name] + 0.002 {
            return Err("Source video is shorter than the edited clip".into());
        }
        // Keep a little context for the tempo and resampling filters on partial clips.
        let skipped = (span.start / SAMPLE_RATE).saturating_sub(1);
        let first = span.start - skipped * SAMPLE_RATE;
        let last = span.end - skipped * SAMPLE_RATE;
        let mut command = tool("ffmpeg");
        command
            .args(["-v", "error", "-nostdin", "-xerror", "-threads", "2", "-vn"])
            .args(["-ss", &format!("{:.9}", start + skipped as f64)])
            .args([
                "-t",
                &format!("{:.9}", last as f64 / SAMPLE_RATE as f64 + 0.25),
            ]);
        source(&mut command, &files[name])?;
        let filters = clip_audio(clip, Some(0), skipped);
        command
            .args(["-filter_complex_threads", "1", "-filter_complex"])
            .arg(format!(
                "{filters},atrim=start_sample={first}:end_sample={last},asetpts=PTS-STARTPTS[a]"
            ))
            .args(["-map", "[a]", "-ac", "1", "-f", "f32le", "pipe:1"])
            .stdout(joined.try_clone().map_err(|_| failed)?);
        samples += span.end - span.start;
        if !wait(&mut command, cancel)?.success()
            || joined.metadata().map_err(|_| failed)?.len() != samples * 4
        {
            return Err("Could not decode the complete sound interval".into());
        }
    }
    drop(joined);
    let output = dir.path().join("speech.mp3");
    let mut command = tool("ffmpeg");
    command
        .args([
            "-v", "error", "-nostdin", "-f", "f32le", "-ar", "48000", "-ac", "1", "-i",
        ])
        .arg(pcm)
        .args([
            "-map_metadata",
            "-1",
            "-ac",
            "1",
            "-ar",
            "24000",
            "-b:a",
            "48k",
        ])
        .arg(&output)
        .stderr(Stdio::null())
        .stdout(Stdio::null());
    if !wait(&mut command, cancel)?.success() {
        return Err(failed.into());
    }
    fs::read(output).map_err(|_| failed.into())
}

/// The whole sound of a video as an .m4a file: as it is when it is AAC, converted when not.
/// Notes in the video, such as where it was filmed, stay out of it.
pub(crate) fn sound(path: &Path, output: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let info = metadata_as(path, SOUND_FORMATS)?;
    let codec = info["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|stream| stream["codec_type"] == "audio")
        .ok_or("This video has no sound")?["codec_name"]
        .as_str();
    let how: &[&str] = match codec {
        Some("aac") => &["-c:a", "copy"],
        _ => &["-c:a", "aac", "-b:a", "192k"],
    };
    let log = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    let mut command = tool("ffmpeg");
    command
        .args(["-v", "error", "-nostdin", "-y"])
        .args(["-protocol_whitelist", "file,pipe", "-format_whitelist"])
        .args([SOUND_FORMATS, "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-map_metadata", "-1"])
        .args(how)
        .args(["-movflags", "+faststart", "-f", "ipod"])
        .arg(output);
    run(&mut command, log.path(), cancel)
}

fn run(command: &mut Command, log: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let said = fs::File::create(log).map_err(|e| e.to_string())?;
    command.stdout(Stdio::null()).stderr(Stdio::from(said));
    if wait(command, cancel)?.success() {
        Ok(())
    } else {
        let detail = fs::read_to_string(log).unwrap_or_default();
        Err(format!("Could not read the sound: {}", detail.trim()))
    }
}

fn wait(command: &mut Command, cancel: &AtomicBool) -> Result<ExitStatus, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start FFmpeg or ffprobe: {e}"))?;
    loop {
        let status = child.try_wait();
        if let Ok(Some(status)) = status {
            return Ok(status);
        }
        if status.is_err() || cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(STOPPED.into());
        }
        thread::sleep(Duration::from_millis(30));
    }
}

/// The frame at `at`, or the last one before it when the picture ends sooner than the file.
fn frame(
    path: &Path,
    at: f64,
    (width, height): (u32, u32),
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    for earlier in [0.0, 0.2, 1.0, 3.0] {
        if cancel.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let from = (at - earlier).max(0.0);
        let output = tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-threads",
                "2",
                "-ss",
                &format!("{from:.6}"),
            ])
            .args(["-protocol_whitelist", "file,pipe", "-format_whitelist"])
            .args([MEDIA_FORMATS, "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-frames:v", "1", "-vf"])
            .arg(format!("scale={width}:{height},setsar=1"))
            .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
            .output()
            .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "Could not read the video: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        if output.stdout.len() == (width * height * 3) as usize {
            return Ok(output.stdout);
        }
        if from == 0.0 {
            break;
        }
    }
    Err(format!("No picture at {at:.1} seconds"))
}

/// How many columns show `count` frames largest, and the size of a frame then. A frame is never
/// larger than it was filmed; frames that all fit so make the most even sheet.
fn layout(count: u32, width: u32, height: u32) -> (u32, (u32, u32)) {
    let count = count.max(1);
    let room = |frames: u32| f64::from(SHEET_SIDE - GAP * (frames - 1)) / f64::from(frames);
    let mut best = (1, 0.0, u32::MAX);
    for columns in 1..=count {
        let rows = count.div_ceil(columns);
        let wide = room(columns) / f64::from(width);
        let tall = room(rows) / f64::from(height);
        let scale = wide.min(tall).min(1.0);
        let longest = (columns * width).max(rows * height);
        if scale > best.1 || (scale == best.1 && longest < best.2) {
            best = (columns, scale, longest);
        }
    }
    let (columns, scale, _) = best;
    let side = |n: u32| ((f64::from(n) * scale) as u32).max(2);
    (columns, (side(width), side(height)))
}

fn sheet<'a>(
    pictures: impl ExactSizeIterator<Item = &'a [u8]>,
    columns: u32,
    (width, height): (u32, u32),
    max_bytes: usize,
    cancel: &AtomicBool,
) -> Result<Sheet, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let rows = (pictures.len() as u32).div_ceil(columns);
    let side = |count: u32, each: u32| count * each + (count - 1) * GAP;
    let mut all = RgbImage::from_pixel(side(columns, width), side(rows, height), BEHIND);
    let stride = (all.width() * 3) as usize;
    let output: &mut [u8] = all.as_mut();
    for (at, picture) in (0u32..).zip(pictures) {
        let (x, y) = (at % columns * (width + GAP), at / columns * (height + GAP));
        let offset = y as usize * stride + (x * 3) as usize;
        for (row, pixels) in picture.chunks_exact((width * 3) as usize).enumerate() {
            let start = offset + row * stride;
            output[start..start + pixels.len()].copy_from_slice(pixels);
        }
    }
    for quality in [90, 75, 55] {
        if cancel.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(&all)
            .map_err(|e| e.to_string())?;
        if jpeg.len() <= max_bytes {
            return Ok(Sheet {
                jpeg,
                columns,
                faceless: vec![],
            });
        }
    }
    Err("The frames are too large to send; ask for fewer".into())
}

#[cfg(test)]
mod tests {
    use super::super::{footage_with_sound, preview_frame, render};
    use super::*;
    use rushdino_video::Edit;

    fn ready() -> bool {
        tool("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Two seconds of red, then two of blue, with a tone when `sound` names its codec.
    fn film(path: &Path, sound: Option<&str>) {
        let mut command = tool("ffmpeg");
        command
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=red:s=320x180:r=30:d=2")
            .args(["-f", "lavfi", "-i", "color=c=blue:s=320x180:r=30:d=2"]);
        if let Some(codec) = sound {
            command
                .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=4"])
                .args(["-map", "2:a", "-c:a", codec]);
        }
        let made = command
            .args(["-filter_complex", "[0:v][1:v]concat=n=2[v]", "-map", "[v]"])
            .args(["-metadata", "location=+10.7+106.7/", "-pix_fmt", "yuv420p"])
            .arg(path)
            .status()
            .unwrap();
        assert!(made.success());
    }

    fn color(sheet: &RgbImage, x: u32, y: u32) -> &'static str {
        match sheet.get_pixel(x, y).0 {
            [r, _, b] if r > 180 && b < 80 => "red",
            [r, _, b] if b > 180 && r < 80 => "blue",
            _ => "other",
        }
    }

    #[test]
    fn frames_are_as_large_as_the_sheet_allows() {
        assert_eq!(layout(1, 1920, 1080), (1, (1600, 900)));
        assert_eq!(layout(1, 320, 180), (1, (320, 180)));
        let (columns, (width, height)) = layout(6, 1080, 1920);
        assert_eq!(columns, 3);
        assert!(width * 3 + GAP * 2 <= SHEET_SIDE && height * 2 + GAP <= SHEET_SIDE);
        assert_eq!(layout(4, 1920, 1080).0, 2);
        assert_eq!(layout(4, 320, 180), (2, (320, 180)));
        for count in 1..=MAX_FRAMES {
            let (columns, (width, height)) = layout(count, 3840, 2160);
            assert!(columns * (width + GAP) <= SHEET_SIDE + GAP);
            assert!(count.div_ceil(columns) * (height + GAP) <= SHEET_SIDE + GAP);
        }
    }

    #[test]
    fn only_bounded_sets_of_single_frames_can_be_rendered_as_pixels() {
        let mut project = Project::new("stills");
        project
            .apply(Edit::Append {
                path: "film.mp4".into(),
                duration_us: 4_000_000,
            })
            .unwrap();
        let sources = HashMap::new();
        let go = AtomicBool::new(false);
        let inspect = |stills: &Project| {
            project_frames(stills, &sources, 1 << 20, &go)
                .err()
                .unwrap()
        };
        assert!(inspect(&project).contains("single frame"));
        assert!(inspect(&project.stills(&[]).unwrap()).contains("between"));
        let many = project.stills(&[0; MAX_FRAMES as usize + 1]).unwrap();
        assert!(inspect(&many).contains("between"));
        assert!(
            preview_frame(&many, &sources, &Default::default(), &go)
                .unwrap_err()
                .contains("single")
        );
        go.store(true, Ordering::Relaxed);
        let one = project.stills(&[0]).unwrap();
        assert!(inspect(&one).contains("cancelled"));
        assert!(
            preview_frame(&one, &sources, &Default::default(), &go)
                .unwrap_err()
                .contains("cancelled")
        );
    }

    #[test]
    fn a_sheet_shows_the_frames_asked_for_in_order() {
        if !ready() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("film.mp4");
        film(&path, None);
        let go = AtomicBool::new(false);
        // The last is past the last frame, which still shows the end.
        let at = [3.0, 0.5, 1.0, 3.999];
        let sheet = frames(&path, (320, 180), &at, 1 << 20, &go).unwrap();
        assert_eq!(sheet.columns, 2);
        let shown = image::load_from_memory(&sheet.jpeg).unwrap().to_rgb8();
        assert_eq!(shown.dimensions(), (648, 368));
        assert_eq!(color(&shown, 100, 90), "blue");
        assert_eq!(color(&shown, 500, 90), "red");
        assert_eq!(color(&shown, 100, 280), "red");
        assert_eq!(color(&shown, 500, 280), "blue");
        assert!(frames(&path, (320, 180), &at, 10, &go).is_err());
        go.store(true, Ordering::Relaxed);
        assert!(frames(&path, (320, 180), &at, 1 << 20, &go).is_err());
        assert_eq!(sound_length(&path).unwrap(), None);
        assert!(!footage_with_sound(&path).unwrap().1);
    }

    #[test]
    fn a_project_shows_the_frames_of_its_export() {
        if !ready() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("film.mp4");
        film(&path, None);
        let mut project = Project::new("cut");
        for edit in [
            Edit::SetAspect {
                aspect: rushdino_video::Aspect::Landscape,
            },
            Edit::Append {
                path: "film.mp4".into(),
                duration_us: 4_000_000,
            },
            Edit::Split { at: 60 },
            Edit::Move { from: 1, to: 0 },
        ] {
            project.apply(edit).unwrap();
        }
        let sources = HashMap::from([("film.mp4".to_owned(), path)]);
        let go = AtomicBool::new(false);
        let mut stills = project.stills(&[30, 90]).unwrap();
        if cfg!(target_os = "macos") {
            // An odd output frame of a half-speed clip sits between two
            // source pictures. Both face detection and its fallback must work.
            stills.clips[0].source_us += 16_667;
            stills.clips[0].speed = 0.5;
            stills.clips[0].retouch = rushdino_video::Retouch::NATURAL;
        }
        let sheet = project_frames(&stills, &sources, 1 << 20, &go).unwrap();
        assert_eq!(sheet.faceless, [cfg!(target_os = "macos"), false]);
        let shown = image::load_from_memory(&sheet.jpeg).unwrap().to_rgb8();
        assert_eq!((sheet.columns, shown.width()), (1, 1415));
        assert_eq!(color(&shown, 700, 300), "blue");
        assert_eq!(color(&shown, 700, 1200), "red");
        let probe = super::super::PreviewProbe::default();
        let at = |frame| {
            preview_frame(&project.stills(&[frame]).unwrap(), &sources, &probe, &go).unwrap()
        };
        let bgra = at(30);
        assert_eq!(bgra.len(), 640 * 360 * 4);
        let [blue, _, red, alpha] = bgra[..4] else {
            unreachable!()
        };
        assert!(blue > 180 && red < 80 && alpha == 255);
        assert!(probe.0.get().is_some());
        let next = at(90);
        assert!(next[2] > 180 && next[0] < 80);
    }

    #[test]
    fn retimed_frames_keep_the_trim_and_the_last_picture_before_a_cut() {
        if !ready() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("numbered.mp4");
        // Each source frame has a distinct, increasing luma value.
        assert!(
            tool("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "nullsrc=s=64x64:r=30:d=1,geq=lum=20+N*6:cb=128:cr=128",
                    "-c:v",
                    "libx264",
                    "-crf",
                    "0",
                    "-pix_fmt",
                    "yuv420p"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let mut project = Project::new("retimed cut");
        for edit in [
            Edit::Append {
                path: "numbered.mp4".into(),
                duration_us: 1_000_000,
            },
            Edit::Split { at: 15 },
            Edit::Move { from: 1, to: 0 },
            Edit::Speed {
                index: 0,
                speed: 0.5,
            },
            Edit::Speed {
                index: 1,
                speed: 1.3,
            },
        ] {
            project.apply(edit).unwrap();
        }
        let sources = HashMap::from([("numbered.mp4".to_owned(), path)]);
        let go = AtomicBool::new(false);
        let stills = project.stills(&[0, 1, 2, 29, 30, 31, 32]).unwrap();
        let expected = [15, 15, 16, 29, 0, 1, 3];
        let target = Target::Sheet {
            width: 32,
            height: 32,
        };
        let output = compose(&stills, &sources, target, &go).unwrap();
        let (pictures, end) = output.pixels.as_chunks::<{ 32 * 32 * 3 }>();
        assert!(end.is_empty());
        assert_eq!(pictures.len(), expected.len());
        for (picture, frame) in pictures.iter().zip(expected) {
            let gray = ((20 + frame * 6 - 16) as f64 * 255.0 / 219.0).round() as u8;
            let actual = picture[(16 * 32 + 16) * 3];
            assert!(
                actual.abs_diff(gray) <= 2,
                "frame {frame}: {actual} instead of {gray}"
            );
        }
    }

    #[test]
    fn direct_frames_match_the_movie_with_grade_overlay_and_timed_text() {
        if !ready() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("film.mp4");
        film(&path, Some("aac"));
        assert!(footage_with_sound(&path).unwrap().1);
        let mut project = Project::new("layers");
        for edit in [
            Edit::SetAspect {
                aspect: rushdino_video::Aspect::Landscape,
            },
            Edit::Append {
                path: "film.mp4".into(),
                duration_us: 4_000_000,
            },
            Edit::Split { at: 60 },
            Edit::SetGrade {
                index: 0,
                exposure: 10.0,
                saturation: -100.0,
                contrast: 0.0,
            },
            Edit::AddOverlay {
                path: "film.mp4".into(),
                start: 90,
                end: 91,
            },
            Edit::AddCaption {
                start: 85,
                end: 86,
                text: "Tiếng Việt".into(),
            },
            Edit::AddTitle {
                start: 85,
                end: 86,
                text: "Chapter one".into(),
            },
        ] {
            project.apply(edit).unwrap();
        }
        let sources = HashMap::from([("film.mp4".to_owned(), path)]);
        let go = AtomicBool::new(false);
        let stills = project.stills(&[85, 90, 75, 20, 85]).unwrap();
        let (_, (width, height)) = layout(5, 1920, 1080);
        let direct = compose(&stills, &sources, Target::Sheet { width, height }, &go).unwrap();
        let film = dir.path().join("reference.mp4");
        render(&stills, &sources, &film, false, &go).unwrap();
        let decoded = tool("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(film)
            .args(["-vf", &format!("scale={width}:{height},setsar=1")])
            .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
            .output()
            .unwrap();
        assert!(decoded.status.success());
        let bytes = (width * height * 3) as usize;
        assert_eq!(direct.pixels.len(), bytes * 5);
        assert_eq!(decoded.stdout.len(), direct.pixels.len());
        for (i, (actual, expected)) in direct
            .pixels
            .chunks_exact(bytes)
            .zip(decoded.stdout.chunks_exact(bytes))
            .enumerate()
        {
            // The reference has passed through lossy H.264 compression.
            let error: usize = actual
                .iter()
                .zip(expected)
                .map(|(a, b)| a.abs_diff(*b) as usize)
                .sum();
            assert!(
                error < bytes * 3,
                "frame {i}: mean channel error {}",
                error as f64 / bytes as f64
            );
        }
        assert_eq!(&direct.pixels[..bytes], &direct.pixels[4 * bytes..]);
    }

    #[test]
    fn sound_comes_out_whole_or_a_stretch_at_a_time() {
        if !ready() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let go = AtomicBool::new(false);
        for (name, codec) in [("film.mp4", "aac"), ("film.mov", "pcm_s16le")] {
            let path = dir.path().join(name);
            film(&path, Some(codec));
            let output = dir.path().join(format!("{codec}.m4a"));
            sound(&path, &output, &go).unwrap();
            let info = metadata_as(&output, SOUND_FORMATS).unwrap();
            assert_eq!(info["streams"].as_array().unwrap().len(), 1);
            assert_eq!(info["streams"][0]["codec_name"], "aac");
            let long = sound_length(&output).unwrap().unwrap();
            assert!((long - 4.0).abs() < 0.1, "{long}");
            let bytes = fs::read(&output).unwrap();
            assert!(!bytes.windows(5).any(|some| some == b"+10.7"));
            let part = dir.path().join("part.mp3");
            fs::write(&part, speech(&path, 1.0, 1.5, &go).unwrap()).unwrap();
            let long = sound_length(&part).unwrap().unwrap();
            assert!((long - 1.5).abs() < 0.15, "{long}");
        }
        let silent = dir.path().join("silent.mp4");
        film(&silent, None);
        let output = dir.path().join("silent.m4a");
        assert_eq!(
            sound(&silent, &output, &go).unwrap_err(),
            "This video has no sound"
        );
        go.store(true, Ordering::Relaxed);
        assert!(sound(&dir.path().join("film.mov"), &output, &go).is_err());
    }
}
