use crate::captions::{parse_captions, timestamp};
use crate::retouch::Retouch;
use crate::types::{
    id, Aspect, CaptionStyle, Clip, Cue, Edge, Edit, Overlay, Project, Title, Transcript,
    TranscriptSegment, FPS,
};

pub(crate) fn source_frames(frames: u64, speed: f64) -> Result<u64, String> {
    let value = frames as f64 * speed * 1_000_000.0 / FPS;
    if !value.is_finite() || value < 0.0 || value > u64::MAX as f64 {
        return Err("source duration overflow".into());
    }
    Ok(value.round() as u64)
}
/// Whole timeline frames played by a source span in microseconds.
pub fn output_frames(us: u64, speed: f64) -> Result<u64, String> {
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
                || c.zoom.is_some_and(|z| !(1.0..=1.35).contains(&z))
                || !c.speed.is_finite()
                || !(0.1..=8.0).contains(&c.speed)
                || !c.volume.is_finite()
                || !(0.0..=4.0).contains(&c.volume)
                || ![c.exposure, c.saturation, c.contrast]
                    .iter()
                    .all(|v| v.is_finite() && (-100.0..=100.0).contains(v))
                || !c.retouch.is_valid()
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
    /// The clip on screen at a frame of the timeline, with the frame it starts at.
    pub fn clip_at(&self, frame: u64) -> Option<(usize, u64)> {
        let mut start = 0u64;
        self.clips.iter().enumerate().find_map(|(index, clip)| {
            let from = start;
            start = start.saturating_add(clip.frames);
            (frame < start).then_some((index, from))
        })
    }
    /// The pictures at these frames of the timeline and nothing else: a silent project that
    /// shows each of them for one frame, in the given order. A moving overlay shows its start.
    pub fn stills(&self, frames: &[u64]) -> Result<Self, String> {
        let mut stills = Self {
            clips: vec![],
            captions: vec![],
            overlays: vec![],
            titles: vec![],
            transcripts: vec![],
            ..self.clone()
        };
        for (at, &frame) in frames.iter().enumerate() {
            let (start, end) = (at as u64, at as u64 + 1);
            let shown = |from: u64, to: u64| (from..to).contains(&frame);
            let (index, from) = self
                .clip_at(frame)
                .ok_or("the timeline is shorter than that")?;
            let clip = &self.clips[index];
            let last = clip
                .source_duration_us
                .saturating_sub(source_frames(1, clip.speed)?);
            stills.clips.push(Clip {
                id: id(),
                source_us: (clip.source_us + source_frames(frame - from, clip.speed)?).min(last),
                source_span_us: None,
                frames: 1,
                volume: 0.0,
                fade_ms: 0,
                denoise: false,
                ..clip.clone()
            });
            stills.captions.extend(
                self.captions
                    .iter()
                    .filter(|cue| shown(cue.start, cue.end))
                    .map(|cue| Cue {
                        id: id(),
                        start,
                        end,
                        ..cue.clone()
                    }),
            );
            stills.overlays.extend(
                self.overlays
                    .iter()
                    .filter(|overlay| shown(overlay.start, overlay.end))
                    .map(|overlay| Overlay {
                        id: id(),
                        start,
                        end,
                        ..overlay.clone()
                    }),
            );
            stills.titles.extend(
                self.titles
                    .iter()
                    .filter(|title| shown(title.start, title.end))
                    .map(|title| Title {
                        id: id(),
                        start,
                        end,
                        ..title.clone()
                    }),
            );
        }
        stills.validate()?;
        Ok(stills)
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
                    zoom: None,
                    volume: 1.0,
                    fade_ms: 100,
                    denoise: false,
                    exposure: 0.0,
                    saturation: 0.0,
                    contrast: 0.0,
                    retouch: Retouch::default(),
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
            Edit::SetRetouch { index, retouch } => {
                self.clips
                    .get_mut(index)
                    .ok_or("clip index out of bounds")?
                    .retouch = retouch;
            }
            Edit::RetouchAll { from } => {
                let retouch = self
                    .clips
                    .get(from)
                    .ok_or("clip index out of bounds")?
                    .retouch;
                for clip in &mut self.clips {
                    clip.retouch = retouch;
                }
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
