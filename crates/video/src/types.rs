//! Version 1 video timeline. Project and source paths are Space-relative; timeline
//! intervals use 30 fps output frames and are half-open. Source positions are in
//! microseconds. Edits are applied to a clone and committed only after validation.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::retouch::Retouch;

pub(crate) const FPS: f64 = 30.0;
pub(crate) fn id() -> String {
    Uuid::new_v4().to_string()
}
fn one() -> f64 {
    1.0
}
fn yes() -> bool {
    true
}
fn default_font() -> String {
    "Phudu Bold".into()
}
fn default_color() -> String {
    "#FFD900".into()
}
fn default_fade() -> u32 {
    100
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Project {
    pub format: String,
    pub version: u32,
    pub title: String,
    #[serde(default)]
    pub aspect: Aspect,
    #[serde(default)]
    pub fill_frame: bool,
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub captions: Vec<Cue>,
    #[serde(default)]
    pub overlays: Vec<Overlay>,
    #[serde(default)]
    pub titles: Vec<Title>,
    #[serde(default)]
    pub transcripts: Vec<Transcript>,
    #[serde(default)]
    pub caption_style: CaptionStyle,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aspect {
    #[default]
    Portrait,
    Landscape,
    Square,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Clip {
    pub id: String,
    pub path: String,
    pub source_us: u64,
    pub source_duration_us: u64,
    #[serde(default)]
    pub source_span_us: Option<u64>,
    pub frames: u64,
    #[serde(default = "one")]
    pub speed: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
    #[serde(default = "one")]
    pub volume: f64,
    #[serde(default = "default_fade")]
    pub fade_ms: u32,
    #[serde(default)]
    pub denoise: bool,
    #[serde(default)]
    pub exposure: f64,
    #[serde(default)]
    pub saturation: f64,
    #[serde(default)]
    pub contrast: f64,
    #[serde(default, skip_serializing_if = "Retouch::is_off")]
    pub retouch: Retouch,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Cue {
    pub id: String,
    pub start: u64,
    pub end: u64,
    pub text: String,
    #[serde(default)]
    pub locked: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Overlay {
    pub id: String,
    pub path: String,
    pub start: u64,
    pub end: u64,
    #[serde(default)]
    pub locked: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Title {
    pub id: String,
    pub text: String,
    pub start: u64,
    pub end: u64,
    #[serde(default)]
    pub locked: bool,
}
/// Transcript timing is source microseconds, and is never changed by timeline edits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Transcript {
    pub path: String,
    pub segments: Vec<TranscriptSegment>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TranscriptSegment {
    pub start_us: u64,
    pub end_us: u64,
    pub text: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptionStyle {
    pub font: String,
    pub color: String,
    pub one_line: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mobile: bool,
}
impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            font: default_font(),
            color: default_color(),
            one_line: yes(),
            mobile: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Start,
    End,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    tag = "op",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Edit {
    SetFillFrame {
        fill: bool,
    },
    SetAspect {
        aspect: Aspect,
    },
    RemoveOverlay {
        index: usize,
    },
    RemoveTitle {
        index: usize,
    },
    SplitCaption {
        index: usize,
        at: u64,
        left: String,
        right: String,
    },
    Append {
        path: String,
        duration_us: u64,
    },
    Split {
        at: u64,
    },
    Trim {
        index: usize,
        edge: Edge,
        frames: i64,
    },
    Remove {
        index: usize,
    },
    Move {
        from: usize,
        to: usize,
    },
    Speed {
        index: usize,
        speed: f64,
    },
    SetCaption {
        index: usize,
        text: String,
    },
    AddCaption {
        start: u64,
        end: u64,
        text: String,
    },
    RemoveCaption {
        index: usize,
    },
    ImportCaptions {
        content: String,
    },
    AddOverlay {
        path: String,
        start: u64,
        end: u64,
    },
    AddTitle {
        text: String,
        start: u64,
        end: u64,
    },
    SetAudio {
        index: usize,
        volume: f64,
        fade_ms: u32,
        denoise: bool,
    },
    SetGrade {
        index: usize,
        exposure: f64,
        saturation: f64,
        contrast: f64,
    },
    SetRetouch {
        index: usize,
        retouch: Retouch,
    },
    /// Puts the retouch of one clip on every clip.
    RetouchAll {
        from: usize,
    },
}
