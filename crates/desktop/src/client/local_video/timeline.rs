//! Audio from just the clips intersecting a requested half-open output interval.
use std::{
    collections::HashMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use rushdino_video::Project;

use super::{FPS, JobRequest, excerpt, local_disk, sound_span};
use crate::models::spaces::FileKind;

const MAX_CLIPS: usize = 50;
const SAMPLES_PER_FRAME: u64 = excerpt::SAMPLE_RATE / FPS as u64;

pub(super) fn hear(
    root: &Path,
    path: &str,
    ask: &JobRequest,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, f64, f64, f64), String> {
    let (text, revision) = local_disk::whole(root, path)?;
    let project = Project::parse(std::str::from_utf8(&text).map_err(|_| "Invalid video project")?)?;
    let length = project.frames() as f64 / FPS;
    let (from, to) = sound_span(ask, length)?;
    let sample = |at: f64| (at * excerpt::SAMPLE_RATE as f64).round() as u64;
    let (first, last) = (sample(from), sample(to));
    if last <= first || super::tidy(to) <= super::tidy(from) {
        return Err("Choose a longer stretch of the timeline".into());
    }
    let mut parts = Vec::new();
    let mut offset = 0u64;
    for clip in &project.clips {
        if offset >= last {
            break;
        }
        let end = clip
            .frames
            .checked_mul(SAMPLES_PER_FRAME)
            .and_then(|n| offset.checked_add(n))
            .ok_or("Timeline too long")?;
        if end > first {
            if parts.len() >= MAX_CLIPS {
                return Err(format!(
                    "Choose a shorter stretch with at most {MAX_CLIPS} clips"
                ));
            }
            if clip.speed != 1.0 || clip.volume == 0.0 || clip.denoise {
                return Err("Preview needs unmuted 1× clips without denoising. Listen to the rendered video instead".into());
            }
            parts.push((clip, first.saturating_sub(offset)..last.min(end) - offset));
        }
        offset = end;
    }

    // Keep one verified handle per source. FFmpeg never reopens a path supplied by the project.
    let mut files = HashMap::new();
    let mut revisions = HashMap::new();
    for (clip, _) in &parts {
        if cancel.load(Ordering::Relaxed) {
            return Err("Sound preview cancelled".into());
        }
        let name = clip.path.as_str();
        if !files.contains_key(name) {
            if FileKind::from_name(name) != FileKind::Footage {
                return Err("Expected a source video in My Space".into());
            }
            revisions.insert(name, local_disk::inspect(root, name)?);
            files.insert(name, local_disk::file(root, name)?);
        }
    }
    let audio = excerpt::project_speech(&parts, &files, cancel)?;
    for (name, before) in revisions {
        if local_disk::inspect(root, name)? != before {
            return Err("A source changed during the sound preview".into());
        }
    }
    if local_disk::inspect(root, path)?.2 != revision || cancel.load(Ordering::Relaxed) {
        return Err("Sound preview cancelled or project changed".into());
    }
    Ok((audio, from, to, length))
}
