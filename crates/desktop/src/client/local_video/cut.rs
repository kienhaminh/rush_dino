//! Compose an editable timeline from source videos. The caller publishes the project.
use std::{cmp::Ordering, collections::HashMap, path::Path};

use rushdino_video::{Aspect, Edit, Project, TimedText};
use serde::Deserialize;

use super::{local_disk, video_media};
use crate::models::spaces::{FileKind, file_stem};

const MAX_SEGMENTS: usize = 50;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::client) struct CutAsk {
    segments: Vec<Segment>,
    aspect: Option<Aspect>,
    captions: Option<Vec<TimedText>>,
    titles: Option<Vec<TimedText>>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    path: String,
    from: Option<f64>,
    to: Option<f64>,
    speed: Option<f64>,
    zoom: Option<f64>,
}

fn source(root: &Path, path: &str) -> Result<video_media::Footage, String> {
    if FileKind::from_name(path) != FileKind::Footage {
        return Err("Expected a source video (.mov, .mp4, .m4v or .webm)".into());
    }
    let file = local_disk::resolve(root, path)?;
    let before = local_disk::inspect(root, path)?;
    let footage = video_media::footage(&file)
        .map_err(|message| message.replace(file.to_string_lossy().as_ref(), path))?;
    if local_disk::inspect(root, path)? != before {
        return Err("The video changed during inspection".into());
    }
    Ok(footage)
}

impl Segment {
    fn append(&self, project: &mut Project, duration_us: u64) -> Result<(), String> {
        let length = duration_us as f64 / 1e6;
        let from = self.from.unwrap_or(0.0);
        let to = self.to.unwrap_or(length);
        if !(0.0 <= from && from < to && to <= length) {
            return Err(format!("Expected 0 <= from < to <= {length} seconds"));
        }
        let start = (from * 1e6).round() as u64;
        let end = (to * 1e6).round() as u64;
        let index = project.clips.len();
        project.apply(Edit::Append {
            path: self.path.clone(),
            duration_us,
        })?;
        // Speed derives whole output frames from the exact source span, even at 1x.
        // Keeping that span also avoids losing frames when the user changes speed later.
        project.clips[index].zoom = self.zoom;
        project.clips[index].source_us = start;
        project.clips[index].source_span_us = Some(end - start);
        project.apply(Edit::Speed {
            index,
            speed: self.speed.unwrap_or(1.0),
        })
    }
}

pub(in crate::client) fn compose(
    root: &Path,
    output: &str,
    ask: &CutAsk,
) -> Result<String, String> {
    local_disk::parts(output)?;
    if FileKind::from_name(output) != FileKind::Video {
        return Err("Expected a .rdvideo project".into());
    }
    if !(1..=MAX_SEGMENTS).contains(&ask.segments.len()) {
        return Err(format!("Choose between 1 and {MAX_SEGMENTS} segments"));
    }
    let mut project = Project::new(file_stem(output));
    let mut sources = HashMap::new();
    for (index, segment) in ask.segments.iter().enumerate() {
        let path = segment.path.as_str();
        let explain = |reason: String| format!("Segment {} ({path}): {reason}", index + 1);
        let footage = match sources.get(path) {
            Some(&footage) => footage,
            None => {
                let footage = source(root, path).map_err(explain)?;
                sources.insert(path, footage);
                footage
            }
        };
        if index == 0 {
            project.aspect =
                ask.aspect
                    .clone()
                    .unwrap_or_else(|| match footage.width.cmp(&footage.height) {
                        Ordering::Less => Aspect::Portrait,
                        Ordering::Equal => Aspect::Square,
                        Ordering::Greater => Aspect::Landscape,
                    });
        }
        segment
            .append(&mut project, footage.duration_us)
            .map_err(explain)?;
    }
    let captions = ask.captions.as_deref().unwrap_or_default();
    let titles = ask.titles.as_deref().unwrap_or_default();
    project.caption_style.mobile =
        matches!(project.aspect, Aspect::Portrait) && (!captions.is_empty() || !titles.is_empty());
    for (track, is_title) in [(captions, false), (titles, true)] {
        TimedText::validate_track(track, Some(project.frames()))?;
        for cue in track {
            let (start, end) = cue.frames();
            let text = cue.text.trim().to_owned();
            project.apply(if is_title {
                Edit::AddTitle { start, end, text }
            } else {
                Edit::AddCaption { start, end, text }
            })?;
        }
    }
    serde_json::to_string(&project).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};

    use super::*;

    fn ask(request: Value) -> CutAsk {
        serde_json::from_value(request).unwrap()
    }

    #[test]
    fn ordered_ranges_keep_their_source_times_and_remain_editable() {
        let kept = tempfile::tempdir().unwrap();
        let root = kept.path().canonicalize().unwrap();
        fs::create_dir(root.join("takes")).unwrap();
        let Ok(made) = video_media::tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=160x90:r=30:d=4",
            ])
            .arg(root.join("talk.mp4"))
            // The second file is stored landscape but displays as portrait.
            .args(["-vf", "setsar=1/2"])
            .arg(root.join("takes/other.MP4"))
            .status()
        else {
            return;
        };
        assert!(made.success());
        let output = "takes/Rough cut.rdvideo";
        let mut cut = ask(json!({
            "segments": [
                {"path":"talk.mp4", "from":2.123456, "to":3.623456, "speed":1.2},
                {"path":"takes/other.MP4"},
                {"path":"talk.mp4", "from":0.002, "to":0.027, "speed":0.5}
            ],
            "aspect":null
        }));
        let make = |cut: &CutAsk| Project::parse(&compose(&root, output, cut).unwrap()).unwrap();
        let mut project = make(&cut);
        assert_eq!(project.title, "Rough cut");
        assert_eq!(project.aspect, Aspect::Landscape);
        assert_eq!(project.frames(), 37 + 120 + 1);
        let clips = &project.clips;
        assert_eq!(clips[0].source_us, 2_123_456);
        assert_eq!(clips[0].source_span_us, Some(1_500_000));
        assert_eq!(clips[0].source_duration_us, 4_000_000);
        assert_eq!(clips[0].speed, 1.2);
        assert_eq!(clips[1].path, "takes/other.MP4");
        assert_eq!((clips[1].source_us, clips[1].speed), (0, 1.0));
        assert_eq!((clips[2].source_us, clips[2].frames), (2_000, 1));
        assert_eq!(project.clip_at(37), Some((1, 37)));
        project
            .apply(Edit::Speed {
                index: 0,
                speed: 1.0,
            })
            .unwrap();
        assert_eq!(project.clips[0].frames, 45);
        cut.segments.swap(0, 1);
        assert_eq!(make(&cut).aspect, Aspect::Portrait);
        cut.aspect = Some(Aspect::Square);
        assert_eq!(make(&cut).aspect, Aspect::Square);
        assert!(!root.join(output).exists());

        let mut short = ask(json!({
            "segments":[{"path":"talk.mp4","from":0,"to":3,"speed":1.5,"zoom":1.1}],
            "aspect":"portrait",
            "titles":[{"from":0,"to":1,"text":"Hook"}],
            "captions":[{"from":0.5,"to":2,"text":"Lời thoại"}]
        }));
        let edited = make(&short);
        assert!(edited.caption_style.mobile);
        assert_eq!(edited.clips[0].zoom, Some(1.1));
        assert_eq!(edited.titles[0].end, 30);
        assert_eq!(edited.captions[0].end, 60);
        short.segments[0].speed = Some(2.0);
        assert!(compose(&root, output, &short).is_err());

        cut.segments[1].to = Some(4.001);
        let why = compose(&root, output, &cut).unwrap_err();
        assert!(
            why.contains("Segment 2") && why.contains("4 seconds"),
            "{why}"
        );
    }

    #[test]
    fn rejects_invalid_times_and_speeds_including_subframe_output() {
        for wrong in [
            json!({"from":-0.1}),
            json!({"from":1.0, "to":1.0}),
            json!({"from":0.8, "to":0.4}),
            json!({"to":1.01}),
            json!({"to":0.01}),
            json!({"to":0.1, "speed":8.0}),
            json!({"speed":0.09}),
            json!({"speed":8.1}),
        ] {
            let mut request = wrong.clone();
            request["path"] = json!("clip.mov");
            let segment: Segment = serde_json::from_value(request).unwrap();
            assert!(
                segment.append(&mut Project::new("Cut"), 1_000_000).is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn validates_segment_count_and_paths_before_publishing() {
        let kept = tempfile::tempdir().unwrap();
        let root = kept.path().canonicalize().unwrap();
        fs::create_dir(root.join("folder.mp4")).unwrap();
        let segment = json!({"path":"one.mp4"});
        for count in [0, 51] {
            let cut = ask(json!({"segments":vec![segment.clone(); count]}));
            let why = compose(&root, "cut.rdvideo", &cut).unwrap_err();
            assert!(why.contains("50"), "{why}");
        }
        for (path, reason) in [
            ("../one.mp4", "Invalid or private"),
            ("/one.mp4", "Invalid or private"),
            ("private/../one.mp4", "Invalid or private"),
            ("secret.mp4", "Invalid or private"),
            (".hidden/one.mp4", "Invalid or private"),
            ("other.RDVIDEO", "Expected a source video"),
            ("still.png", "Expected a source video"),
            ("folder.mp4", "Not a regular file"),
        ] {
            let cut = ask(json!({"segments":[{"path":path}]}));
            let why = compose(&root, "cut.rdvideo", &cut).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        let cut = ask(json!({"segments":[segment]}));
        for output in ["../cut.rdvideo", "/cut.rdvideo", "cut.mp4"] {
            let why = compose(&root, output, &cut).unwrap_err();
            assert!(!why.contains("Segment"), "{why}");
        }
        assert!(
            serde_json::from_value::<CutAsk>(json!({
                "segments":[segment], "aspect":"narrow"
            }))
            .is_err()
        );
    }
}
