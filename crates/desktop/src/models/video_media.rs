//! FFmpeg-backed composition shared by video previews and exports.
//!
//! Source paths are staged by the caller. No project text is passed to a shell.
pub(crate) mod excerpt;
mod priority;
pub(crate) mod retouch;
pub(crate) mod review;
pub mod strip;
mod window;

pub(crate) use priority::PlaybackPressure;
pub(crate) use window::Window;

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use rushdino_video::{Aspect, Clip, Project};
use serde_json::Value;

const FPS: f64 = 30.0;

/// Start the system codecs in the background before the first edit opens.
#[cfg(target_os = "macos")]
pub(crate) fn warm_playback() {
    unsafe extern "C" {
        fn rd_video_warm();
    }
    // SAFETY: queues a one-time system initialization with no borrowed data.
    unsafe { rd_video_warm() }
}

// Do not allow playlist or concat demuxers to open additional local files.
const VIDEO_FORMATS: &str = "mov,matroska,avi,mpegts";
const MEDIA_FORMATS: &str = "mov,matroska,avi,mpegts,image2,png_pipe,jpeg_pipe,webp_pipe";
/// The same rule for sound: the containers a sound may come in, a video's included.
pub(crate) const SOUND_FORMATS: &str = "mov,matroska,avi,mpegts,mp3,wav,flac,aiff,aac,ogg";

/// Locate command-line media tools for desktop apps launched without a shell PATH.
pub(crate) fn tool(name: &str) -> Command {
    if std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
    {
        return Command::new(name);
    }
    #[cfg(target_os = "macos")]
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let path = Path::new(dir).join(name);
        if path.is_file() {
            return Command::new(path);
        }
    }
    Command::new(name)
}

fn metadata(path: &Path) -> Result<Value, String> {
    metadata_as(path, MEDIA_FORMATS)
}

fn metadata_as(path: &Path, formats: &str) -> Result<Value, String> {
    let output = tool("ffprobe")
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            formats,
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,width,height,duration,nb_frames,sample_aspect_ratio,color_space,color_transfer,color_primaries:stream_side_data=rotation",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("Could not start ffprobe: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not inspect media: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| format!("Invalid ffprobe output: {e}"))
}

// Audio tracks often end a few frames before or after the picture. Base the
// editable range on the actual video stream, padding shorter audio with silence.
fn video_seconds(info: &Value) -> Result<f64, String> {
    let video = info["streams"]
        .as_array()
        .and_then(|streams| streams.iter().find(|s| s["codec_type"] == "video"))
        .ok_or("Source has no video stream")?;
    [&video["duration"], &info["format"]["duration"]]
        .into_iter()
        .filter_map(|v| v.as_str()?.parse::<f64>().ok())
        .find(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| "Video has no usable duration".into())
}

pub fn probe(path: &Path) -> Result<u64, String> {
    let seconds = video_seconds(&metadata(path)?)?;
    if seconds > u64::MAX as f64 / 1_000_000.0 {
        return Err("Media duration is too large".into());
    }
    Ok((seconds * 1_000_000.0).round() as u64)
}

/// A video file as it plays: its length and the size of its picture, turned the way it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Footage {
    pub duration_us: u64,
    pub width: u32,
    pub height: u32,
}

pub fn footage(path: &Path) -> Result<Footage, String> {
    footage_with_sound(path).map(|(footage, _)| footage)
}

/// Read picture and sound details with a single probe when a bot inspects a video.
pub(crate) fn footage_with_sound(path: &Path) -> Result<(Footage, bool), String> {
    let info = metadata_as(path, VIDEO_FORMATS)?;
    let seconds = video_seconds(&info)?;
    let (width, height) = shown_size(&info).ok_or("Video has no usable size")?;
    let footage = Footage {
        duration_us: (seconds * 1_000_000.0).round() as u64,
        width,
        height,
    };
    Ok((footage, audio_duration(&info).is_some()))
}

/// The picture's size on screen: a phone's video is stored on its side with a note on how to
/// turn it, and some cameras store pixels that aren't square.
fn shown_size(info: &Value) -> Option<(u32, u32)> {
    let video = info["streams"]
        .as_array()?
        .iter()
        .find(|s| s["codec_type"] == "video")?;
    let side = |name: &str| video[name].as_u64().filter(|n| (1..=32_768).contains(n));
    let (width, height) = (side("width")? as f64, side("height")? as f64);
    let stretch = video["sample_aspect_ratio"]
        .as_str()
        .and_then(|ratio| ratio.split_once(':'))
        .and_then(|(w, h)| Some(w.parse::<f64>().ok()? / h.parse::<f64>().ok()?))
        .filter(|ratio| ratio.is_finite() && (0.1..=10.0).contains(ratio))
        .unwrap_or(1.0);
    let (width, height) = ((width * stretch).round() as u32, height as u32);
    Some(if turned(video) {
        (height, width)
    } else {
        (width, height)
    })
}

/// Whether the picture is stored on its side.
fn turned(video: &Value) -> bool {
    video["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|data| data["rotation"].as_f64())
        .is_some_and(|degrees| (degrees.abs() / 90.0).round() as i64 % 2 == 1)
}

/// The size of a preview.
pub(crate) fn preview_size(aspect: &Aspect) -> (u32, u32) {
    match aspect {
        Aspect::Portrait => (360, 640),
        Aspect::Landscape => (640, 360),
        Aspect::Square => (640, 640),
    }
}

/// The size of an export.
pub(crate) fn export_size(aspect: &Aspect) -> (u32, u32) {
    match aspect {
        Aspect::Portrait => (1080, 1920),
        Aspect::Landscape => (1920, 1080),
        Aspect::Square => (1080, 1080),
    }
}

/// Filters that fit a source into the frame. Landscape and portrait share the settings. Keep
/// coordinates even for 4:2:0 chroma and center the crop only when the user requests it.
fn framing(fill: bool, width: u32, height: u32) -> String {
    if fill {
        format!(
            "scale={width}:{height}:force_original_aspect_ratio=increase:force_divisible_by=2,crop={width}:{height}"
        )
    } else {
        format!(
            "scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2"
        )
    }
}

/// How long the sound in `path` is.
pub(crate) fn sound_seconds(path: &Path) -> Result<f64, String> {
    let info = metadata_as(path, SOUND_FORMATS)?;
    if !has_audio(&info) {
        return Err("This file has no sound.".into());
    }
    info["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| "This sound has no usable length.".into())
}

fn has_audio(info: &Value) -> bool {
    info["streams"]
        .as_array()
        .is_some_and(|streams| streams.iter().any(|stream| stream["codec_type"] == "audio"))
}

fn audio_duration(info: &Value) -> Option<f64> {
    has_audio(info)
        .then(|| info["format"]["duration"].as_str()?.parse().ok())
        .flatten()
        .filter(|seconds: &f64| seconds.is_finite() && *seconds > 0.0)
}

fn seconds(frames: u64) -> f64 {
    frames as f64 / FPS
}
fn ass_time(frames: u64) -> String {
    // ASS uses centiseconds. A rounded-up start would miss its first frame
    // and can drop a one-frame cue altogether on a sampled contact sheet.
    let cs = frames.saturating_mul(100) / 30;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}
fn ass_text(text: &str) -> String {
    // Neutralize ASS override blocks; preserve Unicode and intentional line breaks.
    text.replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\\N")
}
fn atempo(mut speed: f64) -> String {
    let mut parts = Vec::new();
    while speed > 2.0 {
        parts.push("atempo=2".to_string());
        speed /= 2.0;
    }
    while speed < 0.5 {
        parts.push("atempo=0.5".to_string());
        speed /= 0.5;
    }
    parts.push(format!("atempo={speed:.9}"));
    parts.join(",")
}

/// The export's audio chain. A preview at 1× can seek past whole seconds of a long clip.
/// Put those seconds back on the clock before fading so the envelope stays at the cuts.
fn clip_audio(clip: &Clip, input: Option<usize>, skipped: u64) -> String {
    audio_from(clip, input, skipped as f64)
}

fn audio_from(clip: &Clip, input: Option<usize>, skipped: f64) -> String {
    let duration = seconds(clip.frames);
    let remaining = duration - skipped;
    let mut filters = match input {
        Some(i) => format!(
            "[{i}:a]atrim=start=0.000000000:end={:.9},asetpts=PTS-STARTPTS,{},aresample=48000",
            remaining * clip.speed,
            atempo(clip.speed)
        ),
        None => "anullsrc=r=48000:cl=stereo".to_owned(),
    };
    if clip.denoise && input.is_some() {
        filters.push_str(",afftdn");
    }
    filters.push_str(&format!(",volume={:.9},aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,apad,atrim=duration={remaining:.9}", clip.volume));
    let fade = (clip.fade_ms as f64 / 1000.0).min(duration / 2.0);
    if fade > 0.0 {
        if skipped > 0.0 {
            filters.push_str(&format!(",asetpts=PTS+{skipped:.9}/TB"));
        }
        filters.push_str(&format!(
            ",afade=t=in:st=0:d={fade:.9},afade=t=out:st={:.9}:d={fade:.9}",
            duration - fade
        ));
    }
    filters
}

/// Compose a project to a new MP4. The caller supplies already-staged local inputs. Returns the
/// ids of the clips that should be retouched and show no face.
pub fn render(
    project: &Project,
    sources: &HashMap<String, PathBuf>,
    output: &Path,
    preview: bool,
    cancel: &AtomicBool,
) -> Result<Vec<String>, String> {
    render_with_pressure(
        project,
        sources,
        output,
        preview,
        cancel,
        &PlaybackPressure::default(),
    )
}

/// Only the editor's full preview may yield to interactive playback.
pub(crate) fn render_with_pressure(
    project: &Project,
    sources: &HashMap<String, PathBuf>,
    output: &Path,
    preview: bool,
    cancel: &AtomicBool,
    pressure: &PlaybackPressure,
) -> Result<Vec<String>, String> {
    let target = Target::Movie {
        output,
        preview,
        window: None,
    };
    compose_with_pressure(
        project,
        sources,
        target,
        cancel,
        preview.then_some(pressure),
    )
    .map(|result| result.faceless)
}

/// Pick the same frame on the 30 fps timeline for stills, face detection
/// and retouch. The decoder must keep the preceding pictures on input.
fn sample_frame(speed: f64) -> String {
    format!("setpts=PTS/{speed:.9},fps=30:start_time=0,trim=end_frame=1")
}

/// Owned by one revision of a source in the editor. Repeated seeks should
/// only launch the decoder. Exports and bot inspections always probe afresh.
#[derive(Default)]
pub(crate) struct PreviewProbe(std::sync::OnceLock<Value>);

impl PreviewProbe {
    fn read(&self, file: &Path) -> Result<Value, String> {
        if let Some(info) = self.0.get() {
            return Ok(info.clone());
        }
        let info = metadata(file)?;
        let _ = self.0.set(info.clone());
        Ok(info)
    }
}

/// One edited frame as packed BGRA at the size used for playback.
pub(crate) fn preview_frame(
    still: &Project,
    sources: &HashMap<String, PathBuf>,
    probe: &PreviewProbe,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if still.frames() != 1 {
        return Err("Expected a single preview frame".into());
    }
    compose(still, sources, Target::PreviewFrame(probe), cancel).map(|result| result.pixels)
}

enum Target<'a> {
    Movie {
        output: &'a Path,
        preview: bool,
        window: Option<window::Playback<'a>>,
    },
    PreviewFrame(&'a PreviewProbe),
    Sheet {
        width: u32,
        height: u32,
    },
}

struct Composition {
    faceless: Vec<String>,
    pixels: Vec<u8>,
}

fn compose(
    project: &Project,
    sources: &HashMap<String, PathBuf>,
    target: Target<'_>,
    cancel: &AtomicBool,
) -> Result<Composition, String> {
    compose_with_pressure(project, sources, target, cancel, None)
}

fn compose_with_pressure(
    project: &Project,
    sources: &HashMap<String, PathBuf>,
    target: Target<'_>,
    cancel: &AtomicBool,
    pressure: Option<&PlaybackPressure>,
) -> Result<Composition, String> {
    project
        .validate()
        .map_err(|e| format!("Invalid project: {e}"))?;
    if project.clips.is_empty() {
        return Err("Add a clip before rendering".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".into());
    }
    let mut workspace = tempfile::Builder::new();
    workspace.prefix(".rushdino-video-");
    let temp = match target {
        Target::Movie { output, .. } => workspace.tempdir_in(
            output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        ),
        _ => workspace.tempdir(),
    }
    .map_err(|e| format!("Could not create render workspace: {e}"))?;
    let work = fs::canonicalize(temp.path()).map_err(|e| e.to_string())?;
    let log = fs::File::create(temp.path().join("ffmpeg.log")).map_err(|e| e.to_string())?;
    let (width, height) = match target {
        Target::Movie { preview: true, .. } | Target::PreviewFrame(_) => {
            preview_size(&project.aspect)
        }
        _ => export_size(&project.aspect),
    };
    let movie = matches!(target, Target::Movie { .. });
    let window = match target {
        Target::Movie { window, .. } => window,
        _ => None,
    };
    let mut command = tool("ffmpeg");
    command.current_dir(temp.path());
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    // A sheet has up to twelve independent scalers. A full preview can
    // also run alongside playback, the next window and timeline thumbnails.
    // Reserve unrestricted parallelism for an explicit full-size export.
    if !matches!(target, Target::Movie { preview: false, .. }) {
        command.args(["-filter_complex_threads", "1"]);
    }
    let mut cached = HashMap::new();
    for (i, clip) in project.clips.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Render cancelled".into());
        }
        let path = sources
            .get(&clip.path)
            .ok_or_else(|| format!("Missing source: {}", clip.path))?;
        if !cached.contains_key(path) {
            let info = match target {
                Target::PreviewFrame(probe) => probe.read(path)?,
                _ => match window.and_then(|play| play.probes.get(path)) {
                    Some(probe) => probe.read(path)?,
                    None => metadata(path)?,
                },
            };
            cached.insert(path.clone(), info);
        }
        let info = &cached[path];
        let actual_duration = video_seconds(info)?;
        let required_end = clip.source_us as f64 / 1_000_000.0 + seconds(clip.frames) * clip.speed;
        if required_end > actual_duration + 0.002 {
            return Err(format!("Source is shorter than clip: {}", clip.path));
        }
        if !movie {
            // A slowed frame may repeat the picture just before the requested time.
            // Keep the decoder's pre-roll so the fps filter can choose it.
            command.arg("-noaccurate_seek");
        }
        if let Some(window) = window {
            window.parts[i].seek(&mut command);
        } else {
            command.args([
                "-ss",
                &format!("{:.9}", clip.source_us as f64 / 1_000_000.0),
            ]);
        }
        command
            .args([
                "-threads",
                "2",
                "-protocol_whitelist",
                "file,pipe",
                "-format_whitelist",
                MEDIA_FORMATS,
                "-i",
            ])
            .arg(fs::canonicalize(path).map_err(|e| format!("Could not open source: {e}"))?);
    }
    for (i, overlay) in project.overlays.iter().enumerate() {
        let path = sources
            .get(&overlay.path)
            .ok_or_else(|| format!("Missing overlay: {}", overlay.path))?;
        if let Some(window) = window {
            window.seek_overlay(i, path, &mut command)?;
        }
        command
            .args([
                "-stream_loop",
                "-1",
                "-threads",
                "2",
                "-protocol_whitelist",
                "file,pipe",
                "-format_whitelist",
                MEDIA_FORMATS,
                "-i",
            ])
            .arg(fs::canonicalize(path).map_err(|e| format!("Could not open overlay: {e}"))?);
    }
    // Retouched pictures come after the other inputs, each in place of its clip's own.
    let mut faceless = Vec::new();
    let mut retouched = HashMap::new();
    for (i, clip) in project.clips.iter().enumerate() {
        if clip.retouch.is_off() {
            continue;
        }
        let path = &sources[&clip.path];
        let info = &cached[path];
        let shot = retouch::Shot::new(project, clip, path, info, (width, height))?;
        let picture = work.join(format!("retouched-{i}.mp4"));
        if shot.retouch(&picture, &work, cancel)? {
            let input = project.clips.len() + project.overlays.len() + retouched.len();
            retouched.insert(i, format!("[{input}:v]{}", retouch::colors(info)));
            command
                .args(["-threads", "2", "-format_whitelist", MEDIA_FORMATS, "-i"])
                .arg(picture);
        } else {
            faceless.push(clip.id.clone());
        }
    }
    let mut graph = Vec::new();
    let mut concat = String::new();
    let framing = framing(project.fill_frame, width, height);
    for (i, clip) in project.clips.iter().enumerate() {
        let start = 0.0;
        let duration = seconds(clip.frames);
        let end = start + duration * clip.speed;
        let picture = retouched.get(&i).cloned().unwrap_or_else(|| {
            if !movie {
                return format!("[{i}:v]{},{framing}", sample_frame(clip.speed));
            }
            if let Some(window) = window {
                return format!("[{i}:v]{},{framing}", window.parts[i].picture());
            }
            format!("[{i}:v]trim=start={start:.9}:end={end:.9},setpts=(PTS-STARTPTS)/{:.9},fps=30,{framing}", clip.speed)
        });
        let picture = if let Some(zoom) = clip.zoom.filter(|z| *z > 1.0) {
            let w = (width as f64 / zoom) as u32 & !1;
            let h = (height as f64 / zoom) as u32 & !1;
            format!("{picture},crop={w}:{h},scale={width}:{height}")
        } else {
            picture
        };
        graph.push(format!("{picture},setsar=1,eq=brightness={brightness:.6}:saturation={saturation:.6}:contrast={contrast:.6},tpad=stop_mode=clone:stop_duration={duration:.9},trim=end_frame={frames},setpts=PTS-STARTPTS[v{i}]", frames=clip.frames, brightness=clip.exposure / 100.0, saturation=1.0 + clip.saturation / 100.0, contrast=1.0 + clip.contrast / 100.0));
        concat.push_str(&format!("[v{i}]"));
        if movie {
            let info = &cached[&sources[&clip.path]];
            let input = has_audio(info).then_some(i);
            let filters = match window {
                Some(window) => window.parts[i].audio(input),
                None => clip_audio(clip, input, 0),
            };
            graph.push(format!("{filters},asetpts=PTS-STARTPTS[a{i}]"));
            concat.push_str(&format!("[a{i}]"));
        }
    }
    let count = project.clips.len();
    if window.is_some() {
        // A microsecond concat clock can round just below an overlay's next frame.
        graph.push(format!("{concat}concat=n={count}:v=1:a=1[joined][sound]"));
        graph.push("[joined]settb=1/30,setpts=N[base]".into());
    } else if movie {
        graph.push(format!("{concat}concat=n={count}:v=1:a=1[base][sound]"));
    } else {
        // Without audio, concat gives successive one-frame clips the same timestamp.
        // Restore the timeline clock before evaluating overlays and subtitles.
        graph.push(format!(
            "{concat}concat=n={count}:v=1:a=0,settb=1/30,setpts=N[base]"
        ));
    }
    let mut current = "base".to_string();
    for (i, overlay) in project.overlays.iter().enumerate() {
        let input = project.clips.len() + i;
        graph.push(format!("[{input}:v]setpts=PTS-STARTPTS+{:.9}/TB,scale={width}:{height}:force_original_aspect_ratio=decrease[ov{i}]", seconds(overlay.start)));
        graph.push(format!("[{current}][ov{i}]overlay=(W-w)/2:(H-h)/2:enable='between(n,{},{})':shortest=0[out{i}]", overlay.start, overlay.end.saturating_sub(1)));
        current = format!("out{i}");
    }
    if !project.captions.is_empty() || !project.titles.is_empty() {
        let font = project.caption_style.font.replace([',', '\n', '\r'], " ");
        let color = project
            .caption_style
            .color
            .strip_prefix('#')
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .filter(|_| project.caption_style.color.len() == 7)
            .ok_or("Invalid caption color")?;
        let ass_color = format!(
            "&H00{:02X}{:02X}{:02X}",
            color & 255,
            color >> 8 & 255,
            color >> 16 & 255
        );
        let (ass_width, ass_height) = match project.aspect {
            Aspect::Portrait => (1080, 1920),
            Aspect::Landscape => (1920, 1080),
            Aspect::Square => (1080, 1080),
        };
        // Leave space for the phone's top bar, action buttons and lower description.
        let mobile = project.caption_style.mobile && matches!(project.aspect, Aspect::Portrait);
        let side = if mobile { 120 } else { 20 };
        let width = ass_width;
        let height = ass_height;
        let mut ass = format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nWrapStyle: 0\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Caption,{},{},{},&H000000FF,&H00101010,&H80000000,-1,0,0,0,100,100,0,0,1,{},0,2,{side},{side},{},1\nStyle: Title,Arial,{},&H00000000,&H000000FF,&H00FFFFFF,&H00FFFFFF,-1,0,0,0,100,100,0,0,3,{},0,8,{side},{side},{},1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            font,
            if mobile { 78 } else { height / 22 },
            ass_color,
            height / 320,
            if mobile { 400 } else { height / 12 },
            if mobile { 76 } else { height / 18 },
            height / 150,
            if mobile { 204 } else { height / 12 }
        );
        for cue in &project.captions {
            ass.push_str(&format!(
                "Dialogue: 0,{},{},Caption,,0,0,0,,{}\n",
                ass_time(cue.start),
                ass_time(cue.end),
                ass_text(&cue.text)
            ));
        }
        for title in &project.titles {
            ass.push_str(&format!(
                "Dialogue: 1,{},{},Title,,0,0,0,,{}\n",
                ass_time(title.start),
                ass_time(title.end),
                ass_text(&title.text)
            ));
        }
        let subtitles = temp.path().join("captions.ass");
        fs::write(&subtitles, ass).map_err(|e| format!("Could not write subtitles: {e}"))?;
        graph.push(format!(
            "[{current}]ass=filename='{}'[subtitled]",
            "captions.ass"
        ));
        current = "subtitled".to_string();
    }
    // Composite the sheet at export resolution, including text and retouch. Only
    // the finished pictures may be resized to fit the model's image budget.
    if let Target::Sheet { width, height } = target {
        graph.push(format!(
            "[{current}]format=yuv420p,scale={width}:{height},setsar=1[sheet]"
        ));
        current = "sheet".into();
    }
    let script = work.join("filter.txt");
    fs::write(&script, graph.join(";\n"))
        .map_err(|e| format!("Could not write render plan: {e}"))?;
    command
        .arg("-filter_complex_script")
        .arg(&script)
        .args(["-map", &format!("[{current}]")]);
    let rendered = if let Target::Movie { preview, .. } = target {
        command.args([
            "-map",
            "[sound]",
            "-t",
            &format!("{:.9}", seconds(project.frames())),
            "-c:v",
            "libx264",
            "-preset",
            if preview { "ultrafast" } else { "medium" },
            "-crf",
            if preview { "26" } else { "18" },
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
        ]);
        if window.is_some() {
            command.args([
                "-xerror",
                "-abort_on",
                "empty_output_stream",
                "-progress",
                "progress.txt",
            ]);
        }
        // A paused seek decodes from the preceding keyframe. Limit that work to
        // less than half a second of pictures in the disposable preview only.
        if preview {
            command.args(["-g", "12", "-threads:v", "2"]);
        }
        work.join("output.mp4")
    } else {
        command.args([
            "-an",
            "-frames:v",
            &count.to_string(),
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            if matches!(target, Target::PreviewFrame(_)) {
                "bgra"
            } else {
                "rgb24"
            },
            "-f",
            "rawvideo",
        ]);
        work.join("frames.raw")
    };
    command
        .arg(&rendered)
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
    let mut background = false;
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Render cancelled".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if let Some(low) = pressure.and_then(|p| p.change(&mut background)) {
                    priority::set_background(&child, low);
                }
                thread::sleep(Duration::from_millis(if movie && window.is_none() {
                    50
                } else {
                    5
                }));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Could not wait for ffmpeg: {e}"));
            }
        }
    };
    if !status.success() {
        let detail = fs::read_to_string(temp.path().join("ffmpeg.log")).unwrap_or_default();
        return Err(format!("Render failed: {}", detail.trim()));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".into());
    }
    let pixels = match target {
        Target::PreviewFrame(_) => read_pixels(&rendered, width * height * 4)?,
        Target::Sheet { width, height } => {
            read_pixels(&rendered, width * height * 3 * count as u32)?
        }
        Target::Movie { output, .. } => {
            if window.is_some() {
                window::verify_progress(&work, project.frames())?;
            } else {
                verify_movie(&rendered, project.frames(), (width, height))?;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err("Render cancelled".into());
            }
            // Hard linking is atomic and fails rather than replacing an existing export.
            fs::hard_link(&rendered, output).map_err(|e| format!("Could not save render: {e}"))?;
            Vec::new()
        }
    };
    Ok(Composition { faceless, pixels })
}

fn read_pixels(path: &Path, expected: u32) -> Result<Vec<u8>, String> {
    let bytes = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if bytes != u64::from(expected) {
        return Err(format!(
            "Rendered {bytes} bytes of video; expected {expected}"
        ));
    }
    fs::read(path).map_err(|e| e.to_string())
}

fn verify_movie(
    rendered: &Path,
    expected_frames: u64,
    (width, height): (u32, u32),
) -> Result<(), String> {
    let result = metadata(rendered)?;
    let streams = result["streams"]
        .as_array()
        .ok_or("Rendered file has no streams")?;
    let video = streams
        .iter()
        .find(|stream| stream["codec_type"] == "video")
        .ok_or("Rendered file has no video")?;
    let audio = streams
        .iter()
        .find(|stream| stream["codec_type"] == "audio")
        .ok_or("Rendered file has no audio")?;
    let frames = video["nb_frames"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or("Could not verify rendered frames")?;
    if frames != expected_frames {
        return Err(format!(
            "Rendered {frames} frames; expected {expected_frames}"
        ));
    }
    let expected = seconds(expected_frames);
    let duration = audio["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| n.is_finite())
        .ok_or("Could not verify rendered audio duration")?;
    if (duration - expected).abs() > 0.025 {
        return Err(format!(
            "Rendered audio duration {duration:.3}s differs from video {expected:.3}s"
        ));
    }
    if video["width"] != width || video["height"] != height {
        return Err("Rendered dimensions differ from the selected video mode".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_video::{Edit, Project};

    #[test]
    fn subtitle_boundaries_cover_the_first_frame_of_each_sample() {
        assert_eq!(ass_time(1), "0:00:00.03");
        assert_eq!(ass_time(2), "0:00:00.06");
        assert_eq!(ass_time(3), "0:00:00.10");
        assert_eq!(ass_time(30), "0:00:01.00");
    }

    #[test]
    fn trim_to_last_video_frame_even_when_audio_continues() {
        let info = serde_json::json!({
            "format": {"duration":"3.000000"},
            "streams":[{"codec_type":"audio","duration":"3.000000"},
                       {"codec_type":"video","duration":"2.900000"}]
        });
        assert_eq!(video_seconds(&info).unwrap(), 2.9);
        let audio_only =
            serde_json::json!({"format":{"duration":"2"},"streams":[{"codec_type":"audio"}]});
        assert!(video_seconds(&audio_only).is_err());
    }

    #[test]
    fn renders_silent_and_audio_clips_and_refuses_overwrite() {
        if Command::new("ffmpeg").arg("-version").output().is_err()
            || Command::new("ffprobe").arg("-version").output().is_err()
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let silent = dir.path().join("silent.mp4");
        let voiced = dir.path().join("voiced.mp4");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=s=160x90:r=30:d=2",
                    "-c:v",
                    "libx264",
                    "-pix_fmt",
                    "yuv420p"
                ])
                .arg(&silent)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=s=160x90:r=30:d=2",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:sample_rate=48000:duration=2",
                    "-c:v",
                    "libx264",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "aac",
                    "-shortest"
                ])
                .arg(&voiced)
                .status()
                .unwrap()
                .success()
        );
        let mut project = Project::new("test");
        project.aspect = Aspect::Landscape;
        project
            .apply(Edit::Append {
                path: "silent.mp4".into(),
                duration_us: 2_000_000,
            })
            .unwrap();
        project
            .apply(Edit::Append {
                path: "voiced.mp4".into(),
                duration_us: 2_000_000,
            })
            .unwrap();
        project
            .apply(Edit::AddCaption {
                start: 59,
                end: 61,
                text: "Tiếng Việt".into(),
            })
            .unwrap();
        project
            .apply(Edit::AddOverlay {
                path: "voiced.mp4".into(),
                start: 59,
                end: 61,
            })
            .unwrap();
        let sources = HashMap::from([("silent.mp4".into(), silent), ("voiced.mp4".into(), voiced)]);
        let output = dir.path().join("out.mp4");
        render(&project, &sources, &output, true, &AtomicBool::new(false)).unwrap();
        assert!((probe(&output).unwrap() as i64 - 4_000_000).abs() < 50_000);
        let info = metadata(&output).unwrap();
        let video = info["streams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|stream| stream["codec_type"] == "video")
            .unwrap();
        assert_eq!(video["width"], 640);
        assert_eq!(video["height"], 360);
        let playlist = dir.path().join("unsafe.m3u8");
        fs::write(&playlist, "#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n").unwrap();
        assert!(probe(&playlist).is_err());
        let apostrophe = dir.path().join("it's a render");
        fs::create_dir(&apostrophe).unwrap();
        let mut one = Project::new("one frame");
        one.clips.push(project.clips[1].clone());
        one.clips[0].source_us = 1_000_000;
        one.clips[0].frames = 1;
        one.clips[0].fade_ms = 0;
        one.captions.push(rushdino_video::Cue {
            id: "short".into(),
            start: 0,
            end: 1,
            text: "Một".into(),
            locked: false,
        });
        let short = apostrophe.join("one.mp4");
        render(&one, &sources, &short, true, &AtomicBool::new(false)).unwrap();
        let result = metadata(&short).unwrap();
        let audio = result["streams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["codec_type"] == "audio")
            .unwrap();
        assert!(audio["duration"].as_str().unwrap().parse::<f64>().unwrap() > 0.02);
        let decoded = tool("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&short)
            .args(["-map", "0:a", "-f", "f32le", "-"])
            .output()
            .unwrap();
        assert!(decoded.status.success());
        assert!(
            decoded
                .stdout
                .as_chunks::<4>()
                .0
                .iter()
                .any(|sample| f32::from_le_bytes(*sample).abs() > 0.001)
        );
        let before = fs::read(&output).unwrap();
        assert!(render(&project, &sources, &output, true, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&output).unwrap(), before);
        let cancelled = dir.path().join("cancelled.mp4");
        assert!(render(&project, &sources, &cancelled, true, &AtomicBool::new(true)).is_err());
        assert!(!cancelled.exists());
    }
}
