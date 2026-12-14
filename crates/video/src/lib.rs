//! Version 1 video timeline. Project and source paths are Space-relative; timeline
//! intervals use 30 fps output frames and are half-open. Source positions are in
//! microseconds. Edits are applied to a clone and committed only after validation.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const FPS: f64 = 30.0;
fn id() -> String {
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
}
impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            font: default_font(),
            color: default_color(),
            one_line: yes(),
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
}
fn source_frames(frames: u64, speed: f64) -> Result<u64, String> {
    let value = frames as f64 * speed * 1_000_000.0 / FPS;
    if !value.is_finite() || value < 0.0 || value > u64::MAX as f64 {
        return Err("source duration overflow".into());
    }
    Ok(value.round() as u64)
}
fn output_frames(us: u64, speed: f64) -> Result<u64, String> {
    let value = us as f64 * FPS / (speed * 1_000_000.0);
    if !value.is_finite() || value < 1.0 || value > u64::MAX as f64 {
        return Err("duration is shorter than one frame or too large".into());
    }
    Ok(value.floor() as u64)
}
fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains('\0')
        && !path.starts_with('/')
        && !path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == ".." || p.contains(':'))
}
fn range(start: u64, end: u64, total: u64) -> bool {
    start < end && end <= total
}
impl Project {
    pub fn new(title: &str) -> Self {
        Self {
            format: "rushdino.video".into(),
            version: 1,
            title: title.into(),
            aspect: Aspect::default(),
            fill_frame: false,
            clips: vec![],
            captions: vec![],
            overlays: vec![],
            titles: vec![],
            transcripts: vec![],
            caption_style: CaptionStyle::default(),
        }
    }
    pub fn parse(s: &str) -> Result<Self, String> {
        let p: Self = serde_json::from_str(s).map_err(|e| e.to_string())?;
        p.validate()?;
        Ok(p)
    }
    pub fn frames(&self) -> u64 {
        self.clips
            .iter()
            .fold(0u64, |n, c| n.saturating_add(c.frames))
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.format != "rushdino.video" || self.version != 1 {
            return Err("unsupported video project format or version".into());
        }
        let mut ids = std::collections::HashSet::new();
        let mut total = 0u64;
        for c in &self.clips {
            if c.id.is_empty()
                || !ids.insert(&c.id)
                || !valid_path(&c.path)
                || c.frames == 0
                || !c.speed.is_finite()
                || !(0.1..=8.0).contains(&c.speed)
                || !c.volume.is_finite()
                || !(0.0..=4.0).contains(&c.volume)
                || ![c.exposure, c.saturation, c.contrast]
                    .iter()
                    .all(|v| v.is_finite() && (-100.0..=100.0).contains(v))
            {
                return Err("invalid clip".into());
            }
            let end = c
                .source_us
                .checked_add(source_frames(c.frames, c.speed)?)
                .ok_or("source overflow")?;
            // A split can round each source interval independently by one microsecond.
            if end > c.source_duration_us.saturating_add(1) {
                return Err("clip exceeds source duration".into());
            }
            if let Some(span) = c.source_span_us {
                let span_end = c
                    .source_us
                    .checked_add(span)
                    .ok_or("source span overflow")?;
                if span == 0
                    || span_end > c.source_duration_us.saturating_add(1)
                    || source_frames(c.frames, c.speed)? > span.saturating_add(1)
                {
                    return Err("invalid source span".into());
                }
            }
            total = total.checked_add(c.frames).ok_or("timeline overflow")?;
        }
        for (id, start, end, locked_path) in self
            .captions
            .iter()
            .map(|c| (&c.id, c.start, c.end, None))
            .chain(
                self.overlays
                    .iter()
                    .map(|o| (&o.id, o.start, o.end, Some(o.path.as_str()))),
            )
            .chain(self.titles.iter().map(|t| (&t.id, t.start, t.end, None)))
        {
            if id.is_empty()
                || !ids.insert(id)
                || !range(start, end, total)
                || locked_path.is_some_and(|p| !valid_path(p))
            {
                return Err("invalid timeline layer".into());
            }
        }
        for t in &self.transcripts {
            if !valid_path(&t.path) || t.segments.iter().any(|s| s.start_us >= s.end_us) {
                return Err("invalid transcript".into());
            }
        }
        Ok(())
    }
    pub fn apply(&mut self, op: Edit) -> Result<(), String> {
        let mut next = self.clone();
        next.edit(op)?;
        next.validate()?;
        *self = next;
        Ok(())
    }
    pub fn clip_start(&self, index: usize) -> Result<u64, String> {
        if index >= self.clips.len() {
            return Err("clip index out of bounds".into());
        }
        Ok(self.clips[..index].iter().map(|c| c.frames).sum())
    }
    fn ripple(&mut self, start: u64, end: u64, replacement: u64) -> Result<(), String> {
        fn map(x: u64, start: u64, end: u64, replacement: u64) -> Result<u64, String> {
            if x <= start {
                Ok(x)
            } else if x >= end {
                x.checked_sub(end - start)
                    .and_then(|v| v.checked_add(replacement))
                    .ok_or_else(|| "timeline overflow".into())
            } else if end == start {
                Ok(x)
            } else {
                Ok(start
                    + ((x - start) as u128 * replacement as u128 / (end - start) as u128) as u64)
            }
        }
        fn change(
            a: &mut u64,
            b: &mut u64,
            locked: bool,
            start: u64,
            end: u64,
            replacement: u64,
        ) -> Result<(), String> {
            let (new_a, new_b) = if start == end && replacement > 0 {
                (
                    if *a >= start {
                        a.checked_add(replacement).ok_or("timeline overflow")?
                    } else {
                        *a
                    },
                    if *b > start {
                        b.checked_add(replacement).ok_or("timeline overflow")?
                    } else {
                        *b
                    },
                )
            } else {
                (
                    map(*a, start, end, replacement)?,
                    map(*b, start, end, replacement)?,
                )
            };
            if locked && (*a != new_a || *b != new_b) {
                return Err("edit affects a locked layer".into());
            }
            if new_a >= new_b {
                return Err("edit would remove a layer; resolve it first".into());
            }
            *a = new_a;
            *b = new_b;
            Ok(())
        }
        for c in &mut self.captions {
            change(&mut c.start, &mut c.end, c.locked, start, end, replacement)?;
        }
        for o in &mut self.overlays {
            change(&mut o.start, &mut o.end, o.locked, start, end, replacement)?;
        }
        for t in &mut self.titles {
            change(&mut t.start, &mut t.end, t.locked, start, end, replacement)?;
        }
        Ok(())
    }
    fn edit(&mut self, op: Edit) -> Result<(), String> {
        match op {
            Edit::SetFillFrame { fill } => self.fill_frame = fill,
            Edit::SetAspect { aspect } => self.aspect = aspect,
            Edit::RemoveOverlay { index } => {
                if self
                    .overlays
                    .get(index)
                    .ok_or("overlay index out of bounds")?
                    .locked
                {
                    return Err("overlay is locked".into());
                }
                self.overlays.remove(index);
            }
            Edit::RemoveTitle { index } => {
                if self
                    .titles
                    .get(index)
                    .ok_or("title index out of bounds")?
                    .locked
                {
                    return Err("title is locked".into());
                }
                self.titles.remove(index);
            }
            Edit::SplitCaption {
                index,
                at,
                left,
                right,
            } => {
                let cue = self
                    .captions
                    .get_mut(index)
                    .ok_or("caption index out of bounds")?;
                if cue.locked
                    || at <= cue.start
                    || at >= cue.end
                    || left.is_empty()
                    || right.is_empty()
                {
                    return Err("invalid caption split".into());
                }
                let end = cue.end;
                cue.end = at;
                cue.text = left;
                self.captions.insert(
                    index + 1,
                    Cue {
                        id: id(),
                        start: at,
                        end,
                        text: right,
                        locked: false,
                    },
                );
            }
            Edit::Append { path, duration_us } => {
                let frames = output_frames(duration_us, 1.0)?;
                self.clips.push(Clip {
                    id: id(),
                    path,
                    source_us: 0,
                    source_duration_us: duration_us,
                    source_span_us: None,
                    frames,
                    speed: 1.0,
                    volume: 1.0,
                    fade_ms: 100,
                    denoise: false,
                    exposure: 0.0,
                    saturation: 0.0,
                    contrast: 0.0,
                });
            }
            Edit::Split { at } => {
                let mut start = 0;
                let mut found = None;
                for (i, c) in self.clips.iter().enumerate() {
                    let end = start + c.frames;
                    if at > start && at < end {
                        found = Some((i, at - start));
                        break;
                    }
                    start = end;
                }
                let (i, left) = found.ok_or("split must be inside a clip")?;
                let c = &mut self.clips[i];
                let mut right = c.clone();
                right.id = id();
                right.source_us = c
                    .source_us
                    .checked_add(source_frames(left, c.speed)?)
                    .ok_or("source overflow")?;
                right.frames -= left;
                right.source_span_us = None;
                c.frames = left;
                c.source_span_us = None;
                self.clips.insert(i + 1, right);
            }
            Edit::Trim {
                index,
                edge,
                frames,
            } => {
                let start = self.clip_start(index)?;
                let c = &self.clips[index];
                let old = c.frames;
                let new = match edge {
                    Edge::Start => (old as i128) - (frames as i128),
                    Edge::End => (old as i128) + (frames as i128),
                };
                if new <= 0 || new > u64::MAX as i128 {
                    return Err("trim leaves no clip or overflows".into());
                }
                let new = new as u64;
                let source = match edge {
                    Edge::Start => {
                        let delta = source_frames(frames.unsigned_abs(), c.speed)?;
                        if frames >= 0 {
                            c.source_us.checked_add(delta)
                        } else {
                            c.source_us.checked_sub(delta)
                        }
                        .ok_or("trim exceeds source")?
                    }
                    Edge::End => c.source_us,
                };
                match edge {
                    Edge::Start => {
                        if frames >= 0 {
                            self.ripple(start, start + frames as u64, 0)?;
                        } else {
                            self.ripple(start, start, frames.unsigned_abs())?;
                        }
                    }
                    Edge::End => {
                        if frames >= 0 {
                            self.ripple(start + old, start + old, frames as u64)?;
                        } else {
                            self.ripple(start + new, start + old, 0)?;
                        }
                    }
                }
                self.clips[index].source_us = source;
                self.clips[index].frames = new;
                self.clips[index].source_span_us = None;
            }
            Edit::Remove { index } => {
                let start = self.clip_start(index)?;
                let end = start + self.clips[index].frames;
                self.ripple(start, end, 0)?;
                self.clips.remove(index);
            }
            Edit::Move { from, to } => {
                self.clip_start(from)?;
                self.clip_start(to)?;
                if from != to {
                    if !self.overlays.is_empty() || !self.titles.is_empty() {
                        return Err(
                            "moving clips with overlays or titles requires resolving their anchors"
                                .into(),
                        );
                    }
                    let mut starts = Vec::new();
                    let mut pos = 0;
                    for clip in &self.clips {
                        starts.push(pos);
                        pos += clip.frames;
                    }
                    let mut owners = Vec::new();
                    for cue in &self.captions {
                        let owner = self
                            .clips
                            .iter()
                            .enumerate()
                            .find(|(i, c)| {
                                cue.start >= starts[*i] && cue.end <= starts[*i] + c.frames
                            })
                            .map(|(i, _)| i)
                            .ok_or("caption crosses a clip boundary; resolve its anchor")?;
                        owners.push(owner);
                    }
                    let mut order: Vec<usize> = (0..self.clips.len()).collect();
                    let moved = order.remove(from);
                    order.insert(to, moved);
                    let mut new_starts = vec![0; order.len()];
                    let mut pos = 0;
                    for &i in &order {
                        new_starts[i] = pos;
                        pos += self.clips[i].frames;
                    }
                    for (cue, owner) in self.captions.iter_mut().zip(owners) {
                        if cue.locked && starts[owner] != new_starts[owner] {
                            return Err("edit affects a locked layer".into());
                        }
                        cue.start = cue.start - starts[owner] + new_starts[owner];
                        cue.end = cue.end - starts[owner] + new_starts[owner];
                    }
                    let c = self.clips.remove(from);
                    self.clips.insert(to, c);
                }
            }
            Edit::Speed { index, speed } => {
                let start = self.clip_start(index)?;
                if !speed.is_finite() || !(0.1..=8.0).contains(&speed) {
                    return Err("invalid speed".into());
                }
                let c = &self.clips[index];
                let old = c.frames;
                let duration = c.source_span_us.unwrap_or(source_frames(old, c.speed)?);
                let new = output_frames(duration, speed)?;
                self.ripple(start, start + old, new)?;
                self.clips[index].frames = new;
                self.clips[index].speed = speed;
                self.clips[index].source_span_us = Some(duration);
            }
            Edit::SetCaption { index, text } => {
                let c = self
                    .captions
                    .get_mut(index)
                    .ok_or("caption index out of bounds")?;
                if c.locked {
                    return Err("caption is locked".into());
                }
                c.text = text;
            }
            Edit::AddCaption { start, end, text } => self.captions.push(Cue {
                id: id(),
                start,
                end,
                text,
                locked: false,
            }),
            Edit::RemoveCaption { index } => {
                if self
                    .captions
                    .get(index)
                    .ok_or("caption index out of bounds")?
                    .locked
                {
                    return Err("caption is locked".into());
                }
                self.captions.remove(index);
            }
            Edit::ImportCaptions { content } => {
                if self.captions.iter().any(|c| c.locked) {
                    return Err("caption is locked".into());
                }
                let captions = parse_captions(&content)?;
                if captions
                    .iter()
                    .any(|c| !range(c.start, c.end, self.frames()))
                {
                    return Err("caption interval outside timeline".into());
                }
                if self.clips.len() == 1
                    && self.clips[0].source_us == 0
                    && self.clips[0].speed == 1.0
                    && self.transcripts.is_empty()
                {
                    let clip = &self.clips[0];
                    if clip.frames == output_frames(clip.source_duration_us, 1.0)? {
                        self.transcripts.push(Transcript {
                            path: clip.path.clone(),
                            segments: captions
                                .iter()
                                .map(|c| TranscriptSegment {
                                    start_us: ((c.start as u128 * 1_000_000 / 30)
                                        .min(u64::MAX as u128))
                                        as u64,
                                    end_us: ((c.end as u128 * 1_000_000 / 30).min(u64::MAX as u128))
                                        as u64,
                                    text: c.text.clone(),
                                })
                                .collect(),
                        });
                    }
                }
                self.captions = captions;
            }
            Edit::AddOverlay { path, start, end } => self.overlays.push(Overlay {
                id: id(),
                path,
                start,
                end,
                locked: false,
            }),
            Edit::AddTitle { text, start, end } => self.titles.push(Title {
                id: id(),
                text,
                start,
                end,
                locked: false,
            }),
            Edit::SetAudio {
                index,
                volume,
                fade_ms,
                denoise,
            } => {
                let c = self
                    .clips
                    .get_mut(index)
                    .ok_or("clip index out of bounds")?;
                c.volume = volume;
                c.fade_ms = fade_ms;
                c.denoise = denoise;
            }
            Edit::SetGrade {
                index,
                exposure,
                saturation,
                contrast,
            } => {
                let c = self
                    .clips
                    .get_mut(index)
                    .ok_or("clip index out of bounds")?;
                c.exposure = exposure;
                c.saturation = saturation;
                c.contrast = contrast;
            }
        }
        Ok(())
    }
    pub fn srt(&self) -> String {
        let mut cues = self.captions.clone();
        cues.sort_by_key(|c| c.start);
        cues.iter()
            .enumerate()
            .map(|(i, c)| {
                format!(
                    "{}\n{} --> {}\n{}\n\n",
                    i + 1,
                    timestamp(c.start),
                    timestamp(c.end),
                    c.text
                )
            })
            .collect()
    }
}
fn timestamp(frame: u64) -> String {
    let ms = (frame as u128 * 1000 / 30) as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}
fn parse_time(s: &str) -> Result<u64, String> {
    let s = s.trim().replace(',', ".");
    let parts: Vec<_> = s.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return Err("invalid caption timestamp".into());
    }
    let sec: f64 = parts[parts.len() - 1]
        .parse()
        .map_err(|_| "invalid caption seconds")?;
    let min: u64 = parts[parts.len() - 2]
        .parse()
        .map_err(|_| "invalid caption minutes")?;
    let hour: u64 = if parts.len() == 3 {
        parts[0].parse().map_err(|_| "invalid caption hours")?
    } else {
        0
    };
    if !sec.is_finite() || !(0.0..60.0).contains(&sec) || min >= 60 {
        return Err("invalid caption timestamp".into());
    }
    let frames = ((hour as f64 * 3600.0 + min as f64 * 60.0 + sec) * FPS).round();
    if frames > u64::MAX as f64 {
        return Err("caption timestamp overflow".into());
    }
    Ok(frames as u64)
}
fn parse_captions(content: &str) -> Result<Vec<Cue>, String> {
    let normalized = content
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut cues = Vec::new();
    for block in normalized.split("\n\n") {
        let mut lines = block.lines().filter(|l| !l.trim().is_empty());
        let Some(first) = lines.next() else { continue };
        if first.trim().starts_with("WEBVTT") || first.trim().starts_with("NOTE") {
            continue;
        }
        let timing = if first.contains("-->") {
            first
        } else {
            lines.next().ok_or("missing caption timing")?
        };
        let (a, b) = timing.split_once("-->").ok_or("missing caption timing")?;
        let end = b.split_whitespace().next().ok_or("missing caption end")?;
        let start = parse_time(a)?;
        let end = parse_time(end)?;
        let text = lines.collect::<Vec<_>>().join("\n");
        if start >= end || text.is_empty() {
            return Err("empty caption or interval".into());
        }
        cues.push(Cue {
            id: id(),
            start,
            end,
            text,
            locked: false,
        });
    }
    if cues.is_empty() {
        return Err("no captions found".into());
    }
    Ok(cues)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn project() -> Project {
        let mut p = Project::new("test");
        p.apply(Edit::Append {
            path: "media/a.mov".into(),
            duration_us: 10_000_000,
        })
        .unwrap();
        p
    }
    #[test]
    fn changing_output_mode_preserves_the_edit_and_round_trips() {
        let mut p = project();
        let original = p.clone();
        assert_eq!(p.aspect, Aspect::Portrait);
        assert!(!p.fill_frame);
        p.apply(Edit::SetAspect {
            aspect: Aspect::Landscape,
        })
        .unwrap();
        p.apply(Edit::SetFillFrame { fill: true }).unwrap();
        let saved = Project::parse(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(saved.aspect, Aspect::Landscape);
        assert!(saved.fill_frame);
        assert_eq!(saved.clips, original.clips);
        assert_eq!(saved.frames(), original.frames());
    }

    #[test]
    fn reject_unknown_properties_instead_of_dropping_them_on_save() {
        let mut json = serde_json::to_value(project()).unwrap();
        json["clips"][0]["futureEffect"] = true.into();
        assert!(Project::parse(&json.to_string()).is_err());
    }
    #[test]
    fn trim_at_13x_extends_output_and_source() {
        let mut p = project();
        p.apply(Edit::Speed {
            index: 0,
            speed: 1.3,
        })
        .unwrap();
        p.apply(Edit::Trim {
            index: 0,
            edge: Edge::End,
            frames: -3,
        })
        .unwrap();
        let before = p.clips[0].clone();
        p.apply(Edit::Trim {
            index: 0,
            edge: Edge::End,
            frames: 3,
        })
        .unwrap();
        let after = &p.clips[0];
        assert_eq!(after.frames - before.frames, 3);
        assert_eq!(
            source_frames(after.frames, after.speed).unwrap()
                - source_frames(before.frames, before.speed).unwrap(),
            130_000
        );
    }
    #[test]
    fn cross_join_layers_survive_and_shift() {
        let mut p = project();
        p.apply(Edit::Split { at: 150 }).unwrap();
        p.apply(Edit::AddCaption {
            start: 140,
            end: 170,
            text: "Hello".into(),
        })
        .unwrap();
        p.apply(Edit::AddOverlay {
            path: "image.png".into(),
            start: 140,
            end: 200,
        })
        .unwrap();
        p.apply(Edit::Trim {
            index: 0,
            edge: Edge::End,
            frames: -3,
        })
        .unwrap();
        assert_eq!((p.captions[0].start, p.captions[0].end), (140, 167));
        assert_eq!((p.overlays[0].start, p.overlays[0].end), (140, 197));
    }
    #[test]
    fn locked_and_disappearing_layers_reject_atomically() {
        let mut p = project();
        p.apply(Edit::Split { at: 150 }).unwrap();
        p.apply(Edit::AddCaption {
            start: 160,
            end: 170,
            text: "text".into(),
        })
        .unwrap();
        p.captions[0].locked = true;
        let before = p.clone();
        assert!(p.apply(Edit::Remove { index: 0 }).is_err());
        assert_eq!(p, before);
        p.captions[0].locked = false;
        let before = p.clone();
        assert!(p.apply(Edit::Remove { index: 1 }).is_err());
        assert_eq!(p, before);
    }
    #[test]
    fn insertion_boundary_moves_later_layer_not_prior_layer() {
        let mut p = project();
        p.apply(Edit::Trim {
            index: 0,
            edge: Edge::End,
            frames: -30,
        })
        .unwrap();
        p.apply(Edit::Split { at: 120 }).unwrap();
        p.apply(Edit::AddCaption {
            start: 100,
            end: 120,
            text: "before".into(),
        })
        .unwrap();
        p.apply(Edit::AddCaption {
            start: 120,
            end: 130,
            text: "after".into(),
        })
        .unwrap();
        p.apply(Edit::Trim {
            index: 0,
            edge: Edge::End,
            frames: 3,
        })
        .unwrap();
        assert_eq!((p.captions[0].start, p.captions[0].end), (100, 120));
        assert_eq!((p.captions[1].start, p.captions[1].end), (123, 133));
    }
    #[test]
    fn caption_import_roundtrip_and_unchanged_tracks() {
        let mut p = project();
        let clips = p.clips.clone();
        p.apply(Edit::ImportCaptions {
            content: "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nXin chào\n".into(),
        })
        .unwrap();
        assert_eq!(p.clips, clips);
        assert_eq!((p.captions[0].start, p.captions[0].end), (30, 60));
        let s = p.srt();
        p.apply(Edit::ImportCaptions { content: s }).unwrap();
        assert_eq!(p.captions[0].text, "Xin chào");
        assert_eq!(
            Project::parse(&serde_json::to_string(&p).unwrap()).unwrap(),
            p
        );
    }
    #[test]
    fn bad_paths_and_out_of_bounds_edits_leave_project_intact() {
        let mut p = project();
        let before = p.clone();
        assert!(p
            .apply(Edit::Append {
                path: "../bad.mov".into(),
                duration_us: 1_000_000
            })
            .is_err());
        assert!(p
            .apply(Edit::Trim {
                index: 0,
                edge: Edge::Start,
                frames: -1
            })
            .is_err());
        assert!(p
            .apply(Edit::Speed {
                index: 0,
                speed: f64::NAN
            })
            .is_err());
        assert_eq!(p, before);
    }
    #[test]
    fn speed_round_trip_retains_source_span() {
        let mut p = project();
        for _ in 0..5 {
            p.apply(Edit::Speed {
                index: 0,
                speed: 1.3,
            })
            .unwrap();
            p.apply(Edit::Speed {
                index: 0,
                speed: 1.0,
            })
            .unwrap();
        }
        assert_eq!(p.frames(), 300);
    }
    #[test]
    fn moving_clip_moves_only_owned_captions() {
        let mut p = project();
        p.apply(Edit::Split { at: 120 }).unwrap();
        p.apply(Edit::AddCaption {
            start: 30,
            end: 60,
            text: "a".into(),
        })
        .unwrap();
        p.apply(Edit::AddCaption {
            start: 130,
            end: 150,
            text: "b".into(),
        })
        .unwrap();
        p.apply(Edit::Move { from: 0, to: 1 }).unwrap();
        assert_eq!((p.captions[0].start, p.captions[0].end), (210, 240));
        assert_eq!((p.captions[1].start, p.captions[1].end), (10, 30));
    }
}
