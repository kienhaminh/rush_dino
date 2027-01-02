//! A seekable piece of the edited timeline for interactive playback.
use super::*;
use std::ops::Range;

pub(crate) struct Window<'a> {
    project: Project,
    parts: Vec<Part<'a>>,
    overlay_offsets: Vec<u64>,
}

impl<'a> Window<'a> {
    pub(crate) fn new(project: &'a Project, span: Range<u64>) -> Result<Self, String> {
        project.validate()?;
        if span.is_empty() || span.end > project.frames() {
            return Err("Invalid playback range".into());
        }
        let mut view = Project {
            aspect: project.aspect.clone(),
            fill_frame: project.fill_frame,
            caption_style: project.caption_style.clone(),
            ..Project::new(&project.title)
        };
        let mut parts = Vec::new();
        let mut end = 0;
        for clip in &project.clips {
            let start = end;
            end += clip.frames;
            if start >= span.end {
                break;
            }
            if end <= span.start {
                continue;
            }
            let offset = span.start.saturating_sub(start);
            let frames = end.min(span.end) - start - offset;
            let source_us = clip.source_us + (seconds(offset) * clip.speed * 1e6).round() as u64;
            // Retouch only the visible frames. Keep the original clip for audio envelopes.
            view.clips.push(Clip {
                source_us,
                source_span_us: None,
                frames,
                ..clip.clone()
            });
            parts.push(Part {
                clip,
                offset,
                frames,
            });
        }
        let overlaps = |start: u64, end: u64| start < span.end && end > span.start;
        let mut overlay_offsets = Vec::new();
        for layer in &project.overlays {
            if overlaps(layer.start, layer.end) {
                overlay_offsets.push(span.start.saturating_sub(layer.start));
                view.overlays.push(layer.clone());
            }
        }
        view.captions.extend(
            project
                .captions
                .iter()
                .filter(|c| overlaps(c.start, c.end))
                .cloned(),
        );
        view.titles.extend(
            project
                .titles
                .iter()
                .filter(|t| overlaps(t.start, t.end))
                .cloned(),
        );
        for (start, end) in view
            .overlays
            .iter_mut()
            .map(|o| (&mut o.start, &mut o.end))
            .chain(view.captions.iter_mut().map(|c| (&mut c.start, &mut c.end)))
            .chain(view.titles.iter_mut().map(|t| (&mut t.start, &mut t.end)))
        {
            *start = start.saturating_sub(span.start);
            *end = (*end).min(span.end) - span.start;
        }
        Ok(Self {
            project: view,
            parts,
            overlay_offsets,
        })
    }

    pub(crate) fn project(&self) -> &Project {
        &self.project
    }

    pub(crate) fn render(
        &self,
        sources: &HashMap<String, PathBuf>,
        output: &Path,
        probes: &HashMap<PathBuf, &PreviewProbe>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let target = Target::Movie {
            output,
            preview: true,
            window: Some(Playback {
                parts: &self.parts,
                overlay_offsets: &self.overlay_offsets,
                probes,
            }),
        };
        compose(&self.project, sources, target, cancel).map(|_| ())
    }
}

// This temporary MP4 always has explicit H.264 and AAC maps. Require successful
// muxing and both streams, then check final counters without a second ffprobe.
pub(super) fn verify_progress(work: &Path, frames: u64) -> Result<(), String> {
    let progress = fs::read_to_string(work.join("progress.txt")).map_err(|e| e.to_string())?;
    let last = |key: &str| {
        progress
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix(key))
    };
    let count = last("frame=").and_then(|s| s.trim().parse::<u64>().ok());
    let time = last("out_time_us=").and_then(|s| s.parse::<u64>().ok());
    if count != Some(frames)
        || last("progress=") != Some("end")
        || !time.is_some_and(|us| (us as f64 / 1e6 - seconds(frames)).abs() <= 0.025)
    {
        return Err("Incomplete playback segment".into());
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Playback<'a> {
    pub(super) parts: &'a [Part<'a>],
    overlay_offsets: &'a [u64],
    pub(super) probes: &'a HashMap<PathBuf, &'a PreviewProbe>,
}

impl Playback<'_> {
    pub(super) fn seek_overlay(
        &self,
        i: usize,
        path: &Path,
        command: &mut Command,
    ) -> Result<(), String> {
        let offset = self.overlay_offsets[i];
        if offset > 0 {
            // Stills have no duration. Moving overlays start over at each loop.
            let info = match self.probes.get(path) {
                Some(probe) => probe.read(path)?,
                None => metadata(path)?,
            };
            if let Ok(duration) = video_seconds(&info) {
                command.args(["-ss", &format!("{:.9}", seconds(offset) % duration)]);
            }
        }
        Ok(())
    }
}

/// Include context for the tempo filter and for repeated pictures at slow speeds.
/// All offsets count edited frames relative to the real cut, even after a long seek.
pub(super) struct Part<'a> {
    clip: &'a Clip,
    offset: u64,
    frames: u64,
}

impl Part<'_> {
    fn skipped(&self) -> u64 {
        self.offset
            .saturating_sub((3.0 / self.clip.speed).ceil().max(3.0) as u64)
    }

    pub(super) fn seek(&self, command: &mut Command) {
        let start = self.clip.source_us as f64 / 1e6 + seconds(self.skipped()) * self.clip.speed;
        let duration = seconds(self.offset + self.frames - self.skipped()) * self.clip.speed;
        command.args([
            "-ss",
            &format!("{start:.9}"),
            "-t",
            &format!("{:.9}", duration + 0.2),
        ]);
    }

    pub(super) fn picture(&self) -> String {
        let speed = self.clip.speed;
        let lead = self.offset - self.skipped();
        let end = seconds((self.clip.frames - self.offset).min(self.frames + 1) + lead) * speed;
        let origin = if self.skipped() == 0 {
            "PTS-STARTPTS"
        } else {
            "PTS"
        };
        format!(
            "trim=start=0:end={end:.9},setpts=({origin})/{speed:.9},fps=30:start_time=0,tpad=stop_mode=clone:stop_duration=0.1,trim=start_frame={lead},setpts=PTS-STARTPTS"
        )
    }

    pub(super) fn audio(&self, input: Option<usize>) -> String {
        let skipped = self.skipped();
        let filters = audio_from(self.clip, input, seconds(skipped));
        // 48 kHz / 30 fps. Trim samples after fading, before concat resets the clock.
        let first = (self.offset - skipped) * 1600;
        let last = first + self.frames * 1600;
        format!("{filters},atrim=start_sample={first}:end_sample={last}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_video::Edit;

    fn append(project: &mut Project, path: &str, duration_us: u64) {
        project
            .apply(Edit::Append {
                path: path.into(),
                duration_us,
            })
            .unwrap();
    }

    #[test]
    fn bounds_sources_and_rebases_layers_after_a_long_seek() {
        let mut project = Project::new("late");
        append(&mut project, "outside.mp4", 1_000_000);
        append(&mut project, "retimed.mp4", 600_000_000);
        project
            .apply(Edit::Speed {
                index: 1,
                speed: 1.5,
            })
            .unwrap();
        project
            .apply(Edit::AddCaption {
                start: 8999,
                end: 9010,
                text: "speech".into(),
            })
            .unwrap();
        project
            .apply(Edit::AddTitle {
                start: 9010,
                end: 9100,
                text: "title".into(),
            })
            .unwrap();
        for (start, end) in [(0, 9000), (200, 9012), (9090, 9110)] {
            project
                .apply(Edit::AddOverlay {
                    path: "film.mp4".into(),
                    start,
                    end,
                })
                .unwrap();
        }
        let window = Window::new(&project, 9000..9090).unwrap();
        let view = window.project();
        assert_eq!(view.clips.len(), 1);
        assert_eq!(view.clips[0].source_us, 448_500_000);
        assert_eq!(view.frames(), 90);
        assert_eq!((view.captions[0].start, view.captions[0].end), (0, 10));
        assert_eq!((view.titles[0].start, view.titles[0].end), (10, 90));
        assert_eq!(window.overlay_offsets, [8800]);
        assert_eq!((view.overlays[0].start, view.overlays[0].end), (0, 12));
        assert!(Window::new(&project, 9..9).is_err());
        assert!(Window::new(&project, 0..project.frames() + 1).is_err());
    }

    fn decode(path: &Path, args: &[&str]) -> Vec<u8> {
        let result = tool("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(args)
            .arg("-")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }

    #[test]
    fn playback_preserves_real_cuts_and_does_not_fade_at_window_edges() {
        if tool("ffmpeg").arg("-version").output().is_err()
            || tool("ffprobe").arg("-version").output().is_err()
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("film.mp4");
        assert!(
            tool("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "nullsrc=s=64x64:r=30:d=2,geq=lum=20+N*3:cb=128:cr=128",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=500:sample_rate=48000:duration=2",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "0",
                    "-c:a",
                    "aac"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let sources = HashMap::from([("film.mp4".into(), path)]);
        let mut project = Project::new("cut");
        project.aspect = Aspect::Square;
        append(&mut project, "film.mp4", 2_000_000);
        project.clips[0].fade_ms = 500;
        let cancel = AtomicBool::new(false);
        let render = |project: &Project, span: Range<u64>, name: &str| {
            let output = dir.path().join(name);
            let window = Window::new(project, span).unwrap();
            window
                .render(&sources, &output, &HashMap::new(), &cancel)
                .unwrap();
            verify_movie(&output, window.project().frames(), (640, 640)).unwrap();
            output
        };
        let center = render(&project, 20..38, "middle.mp4");
        let audio = decode(&center, &["-vn", "-ac", "1", "-f", "f32le"]);
        let samples = audio.as_chunks::<4>().0;
        for range in [500..1500, 27000..28000] {
            let peak = samples[range]
                .iter()
                .map(|s| f32::from_le_bytes(*s).abs())
                .fold(0.0, f32::max);
            assert!(peak > 0.06, "unexpected fade: {peak}");
        }
        project.apply(Edit::Split { at: 30 }).unwrap();
        project.apply(Edit::Move { from: 1, to: 0 }).unwrap();
        project
            .apply(Edit::Speed {
                index: 0,
                speed: 0.5,
            })
            .unwrap();
        project
            .apply(Edit::Speed {
                index: 1,
                speed: 1.3,
            })
            .unwrap();
        let check = |output: PathBuf, expected: [u8; 7]| {
            let luma = decode(
                &output,
                &["-an", "-vf", "extractplanes=y,crop=1:1", "-f", "rawvideo"],
            );
            for (actual, n) in luma.iter().zip(expected) {
                assert!(
                    actual.abs_diff(20 + n * 3) <= 2,
                    "luma: {luma:?}, expected frames {expected:?}"
                );
            }
            assert_eq!(luma.len(), 7);
        };
        check(
            render(&project, 57..64, "cut.mp4"),
            [58, 59, 59, 0, 1, 3, 4],
        );
        project
            .apply(Edit::AddOverlay {
                path: "film.mp4".into(),
                start: 1,
                end: 80,
            })
            .unwrap();
        check(
            render(&project, 58..65, "overlay.mp4"),
            [57, 58, 59, 0, 1, 2, 3],
        );
    }
}
