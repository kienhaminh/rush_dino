//! Video inspection and editable cuts on the linked computer.
pub(super) mod cut;
mod timeline;

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rushdino_video::{Edit, Project, sound_path};
use serde_json::{Value, json};

use super::{
    local_disk,
    local_jobs::{JobRequest, RetouchAsk},
};
use crate::models::video_media::{self, excerpt};

/// Sooner than the server gives the job to someone else.
const LONGEST: Duration = Duration::from_secs(90);
const STOP_CHECK: Duration = Duration::from_millis(100);
const MAX_FRAMES: u32 = excerpt::MAX_FRAMES;
/// The longest stretch of sound sent at once, which speech recognition takes whole.
const MAX_SOUND_SECONDS: f64 = 180.0;
/// What fits the server's limit in base64.
const MAX_BYTES: usize = 1100 * 1024;
const FPS: f64 = 30.0;

/// Runs `work` off the async threads and tells it to stop when it takes too long or `revoked`
/// is set.
pub(super) async fn bounded<T: Send + 'static>(
    revoked: Arc<AtomicBool>,
    work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    let watched = cancel.clone();
    let mut running = tokio::task::spawn_blocking(move || work(&watched));
    let late = tokio::time::sleep(LONGEST);
    tokio::pin!(late);
    loop {
        tokio::select! {
            done = &mut running => return done.map_err(|e| e.to_string())?,
            _ = &mut late, if !cancel.load(Ordering::Relaxed) => {
                cancel.store(true, Ordering::Relaxed);
            }
            _ = tokio::time::sleep(STOP_CHECK) => {
                if revoked.load(Ordering::Acquire) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        }
    }
}

fn is_project(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".rdvideo")
}

fn tidy(seconds: f64) -> f64 {
    (seconds * 100.0).round() / 100.0
}

/// The moments a bot asked for in a video of `length` seconds.
fn moments(ask: &JobRequest, length: f64) -> Result<Vec<f64>, String> {
    let short = || format!("The video is {length:.1} seconds long");
    if !ask.at.is_empty() {
        if ask.at.len() > MAX_FRAMES as usize {
            return Err(format!("Ask for at most {MAX_FRAMES} frames"));
        }
        if ask.at.iter().any(|at| !(0.0..=length).contains(at)) {
            return Err(short());
        }
        return Ok(ask.at.clone());
    }
    let (from, to) = stretch(ask, length).ok_or_else(short)?;
    let count = ask.frames.clamp(1, MAX_FRAMES);
    // The middle of equal parts, which misses the often empty first and last frames.
    let part = (to - from) / f64::from(count);
    Ok((0..count)
        .map(|index| from + part * (f64::from(index) + 0.5))
        .collect())
}

fn stretch(ask: &JobRequest, length: f64) -> Option<(f64, f64)> {
    let from = ask.from.unwrap_or(0.0);
    let to = ask.to.unwrap_or(length).min(length);
    (from >= 0.0 && from < to).then_some((from, to))
}

/// Frames of a video or of a project's timeline on one picture, and what they are of.
pub(super) fn look(
    root: &Path,
    path: &str,
    ask: &JobRequest,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Video inspection cancelled".into());
    }
    if is_project(path) {
        return look_at_project(root, path, ask, cancel);
    }
    let before = local_disk::inspect(root, path)?;
    let file = local_disk::resolve(root, path)?;
    let (footage, sound) = video_media::footage_with_sound(&file)?;
    let length = footage.duration_us as f64 / 1e6;
    let at = moments(ask, length)?;
    let size = (footage.width, footage.height);
    let sheet = excerpt::frames(&file, size, &at, MAX_BYTES, cancel)?;
    check_inspection(root, [(path, before)], cancel)?;
    Ok(json!({
        "picture": STANDARD.encode(&sheet.jpeg),
        "columns": sheet.columns,
        "times": at.into_iter().map(tidy).collect::<Vec<_>>(),
        "seconds": tidy(length),
        "width": footage.width,
        "height": footage.height,
        "sound": sound,
        "clips": [],
        "clipCount": 0,
    }))
}

// A human or another bot can save a cut, or replace the media behind it,
// while FFmpeg is reading. Never attach old clip numbers to a new picture.
fn check_inspection<'a>(
    root: &Path,
    inputs: impl IntoIterator<Item = (&'a str, (String, u64, String))>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    for (path, before) in inputs {
        if cancel.load(Ordering::Relaxed) {
            return Err("Video inspection cancelled".into());
        }
        if local_disk::inspect(root, path)? != before {
            return Err(format!(
                "{path} changed during inspection. Read the frames again."
            ));
        }
    }
    Ok(())
}

fn look_at_project(
    root: &Path,
    path: &str,
    ask: &JobRequest,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let mut revisions = vec![(path, local_disk::inspect(root, path)?)];
    let text = local_disk::read(root, path)?.file;
    if text.truncated {
        return Err("The project is too large to inspect".into());
    }
    let project = Project::parse(&text.content.ok_or("Not a video project")?)?;
    let count = project.frames();
    if count == 0 {
        return Err("The project has no clips yet".into());
    }
    let at: Vec<u64> = moments(ask, count as f64 / FPS)?
        .into_iter()
        .map(|at| ((at * FPS) as u64).min(count - 1))
        .collect();
    let stills = project.stills(&at)?;
    let mut sources: HashMap<String, PathBuf> = HashMap::new();
    for source in stills
        .clips
        .iter()
        .map(|clip| &clip.path)
        .chain(stills.overlays.iter().map(|overlay| &overlay.path))
    {
        if !sources.contains_key(source) {
            let file = local_disk::resolve(root, source)
                .map_err(|_| format!("{source} is not in My Space"))?;
            revisions.push((source.as_str(), local_disk::inspect(root, source)?));
            sources.insert(source.clone(), file);
        }
    }
    let sheet = excerpt::project_frames(&stills, &sources, MAX_BYTES, cancel)?;
    check_inspection(root, revisions, cancel)?;
    // Clips in view, with where they start and whether any frame of theirs shows a face.
    let mut shown: BTreeMap<usize, (u64, bool)> = BTreeMap::new();
    for (&at, faceless) in at.iter().zip(&sheet.faceless) {
        if let Some((index, start)) = project.clip_at(at) {
            shown.entry(index).or_insert((start, false)).1 |= !faceless;
        }
    }
    let clips: Vec<Value> = shown
        .into_iter()
        .map(|(index, (start, face))| {
            let clip = &project.clips[index];
            json!({
                "clip": index + 1,
                "path": clip.path,
                "from": tidy(start as f64 / FPS),
                "to": tidy((start + clip.frames) as f64 / FPS),
                "sourceFrom": clip.source_us as f64 / 1e6,
                "sourceTo": clip.source_us as f64 / 1e6 + clip.frames as f64 * clip.speed / FPS,
                "speed": clip.speed,
                "retouch": clip.retouch,
                "faceless": !face,
            })
        })
        .collect();
    let (width, height) = video_media::export_size(&project.aspect);
    Ok(json!({
        "picture": STANDARD.encode(&sheet.jpeg),
        "columns": sheet.columns,
        "times": at.iter().map(|&at| tidy(at as f64 / FPS)).collect::<Vec<_>>(),
        "seconds": tidy(count as f64 / FPS),
        "width": width,
        "height": height,
        "sound": true,
        "clips": clips,
        "clipCount": project.clips.len(),
    }))
}

fn sound_span(ask: &JobRequest, length: f64) -> Result<(f64, f64), String> {
    let (from, to) =
        stretch(ask, length).ok_or_else(|| format!("The sound is {length:.1} seconds long"))?;
    Ok((from, to.min(from + MAX_SOUND_SECONDS)))
}

/// A stretch of a file's sound or the sound of the edited timeline, small enough to send.
pub(super) fn hear(
    root: &Path,
    path: &str,
    ask: &JobRequest,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let (audio, from, to, length) = if is_project(path) {
        timeline::hear(root, path, ask, cancel)?
    } else {
        let file = local_disk::resolve(root, path)?;
        let length = excerpt::sound_length(&file)?.ok_or("This file has no sound")?;
        let (from, to) = sound_span(ask, length)?;
        (
            excerpt::speech(&file, from, to - from, cancel)?,
            from,
            to,
            length,
        )
    };
    if audio.len() > MAX_BYTES {
        return Err("This stretch of sound is too large to send; ask for a shorter one".into());
    }
    Ok(json!({
        "audio": STANDARD.encode(audio),
        "from": tidy(from),
        "to": tidy(to),
        "seconds": tidy(length),
    }))
}

/// Saves the sound of the video at `path` as a new file at `output`.
pub(super) fn extract(
    root: &Path,
    path: &str,
    output: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    debug_assert_eq!(output, sound_path(path));
    let file = local_disk::resolve(root, path)?;
    let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
    let sound = staging.path().join("sound.m4a");
    let before = local_disk::inspect(root, path)?;
    excerpt::sound(&file, &sound, cancel)?;
    if local_disk::inspect(root, path)? != before {
        return Err("The video changed meanwhile".into());
    }
    local_disk::publish_render(root, output, &sound, &[], cancel)
}

/// The project in `text` with new retouch amounts on one clip, or on every clip.
pub(super) fn retouched(text: &str, ask: RetouchAsk) -> Result<String, String> {
    let mut project = Project::parse(text)?;
    let count = project.clips.len();
    let clips = match ask.clip {
        Some(clip) if clip < count => clip..clip + 1,
        Some(_) => return Err(format!("The project has {count} clips")),
        None if count == 0 => return Err("The project has no clips yet".into()),
        None => 0..count,
    };
    for index in clips {
        let retouch = project.clips[index].retouch.changed(ask.levels.clone())?;
        project.apply(Edit::SetRetouch { index, retouch })?;
    }
    serde_json::to_string(&project).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "local_video_tests.rs"]
pub(super) mod tests;
