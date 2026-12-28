//! Validate the two directions of video jobs before crossing the device boundary.
use super::{is_plain_path, AppError, Result};
use crate::spaces::kinds::{kind_of, FileKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CutAspect {
    Landscape,
    Portrait,
    Square,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.1, max = 8))]
    speed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 1.35))]
    zoom: Option<f64>,
}

impl Segment {
    /// Match the desktop's rounding per clip. An open-ended last clip still
    /// permits locating every join, but its duration requires a desktop probe.
    pub(crate) fn timing(segments: &[Self]) -> Option<(Vec<f64>, Option<f64>)> {
        let (last, rest) = segments.split_last()?;
        let mut frames = 0u64;
        let mut append = |part: &Self| {
            let end = (part.to? * 1e6).round() as u64;
            let start = (part.from.unwrap_or_default() * 1e6).round() as u64;
            let span =
                rushdino_video::output_frames(end.checked_sub(start)?, part.speed.unwrap_or(1.))
                    .ok()?;
            frames = frames.checked_add(span)?;
            Some((frames as f64 / 30. * 1000.).round() / 1000.)
        };
        let joins = rest.iter().map(&mut append).collect::<Option<Vec<_>>>()?;
        Some((joins, append(last)))
    }
}

pub(super) fn interval(from: Option<f64>, to: Option<f64>) -> bool {
    let start = from.unwrap_or(0.0);
    start >= 0.0 && to.is_none_or(|end| end > start)
}

pub(super) fn cut(
    path: &str,
    segments: Vec<Segment>,
    aspect: Option<CutAspect>,
    captions: Option<Vec<rushdino_video::TimedText>>,
    titles: Option<Vec<rushdino_video::TimedText>>,
) -> Result<Value> {
    if kind_of(path) != FileKind::Video || !(1..=50).contains(&segments.len()) {
        return Err(AppError::Validation(
            "cut requires a new .rdvideo path and 1 to 50 segments".into(),
        ));
    }
    for (index, part) in segments.iter().enumerate() {
        if !is_plain_path(&part.path)?
            || kind_of(&part.path) != FileKind::Footage
            || !interval(part.from, part.to)
            || part.zoom.is_some_and(|z| !(1.0..=1.35).contains(&z))
            || part.speed.is_some_and(|s| !(0.1..=8.0).contains(&s))
        {
            return Err(AppError::Validation(format!(
                "segment {} requires a My Space video file, 0 <= from < to, speed 0.1 to 8 and zoom 1 to 1.35",
                index + 1
            )));
        }
    }
    let duration = Segment::timing(&segments)
        .and_then(|(_, seconds)| seconds)
        .map(|seconds| (seconds * 30.0).round() as u64);
    let mut cut = json!({"segments": segments, "aspect": aspect});
    for (name, track) in [("captions", captions), ("titles", titles)] {
        if let Some(track) = track {
            rushdino_video::TimedText::validate_track(&track, duration)
                .map_err(|error| AppError::Validation(format!("{name}: {error}")))?;
            cut[name] = json!(track);
        }
    }
    Ok(cut)
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Signal {
    Black,
    Freeze,
    Silence,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct Event {
    kind: Signal,
    from: f64,
    to: f64,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct Scan {
    from: f64,
    to: f64,
    seconds: f64,
    width: u32,
    height: u32,
    frames_decoded: u64,
    video_codec: String,
    fps: Option<f64>,
    sound: bool,
    audio_codec: Option<String>,
    audio_seconds: Option<f64>,
    events: Vec<Event>,
    truncated: bool,
}

impl Scan {
    /// A successful decode must account for the requested page, even if no events were found.
    pub(super) fn valid_for(&self, request: &str) -> bool {
        let Ok(window) = serde_json::from_str::<Value>(request) else {
            return false;
        };
        let start = window["from"].as_f64().unwrap_or(0.0);
        let end = window["to"]
            .as_f64()
            .unwrap_or(self.seconds)
            .min(self.seconds)
            .min(start + 180.0);
        let codec = |name: &str| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        };
        self.frames_decoded > 0
            && self.width > 0
            && self.height > 0
            && self.from < self.to
            && self.to <= self.seconds
            && (self.from - start).abs() < 0.001
            && (self.to - end).abs() < 0.001
            && codec(&self.video_codec)
            && self.audio_codec.as_deref().is_none_or(codec)
            && self.events.len() <= 32
            && self.events.iter().all(|e| {
                e.from >= self.from
                    && e.from < e.to
                    && e.to <= self.to
                    && (self.sound || !matches!(e.kind, Signal::Silence))
            })
    }
}
