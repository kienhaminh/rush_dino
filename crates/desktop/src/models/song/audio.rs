//! Offline, deterministic synthesized song preview and WAV export.
//!
//! Rendering is CPU intensive: callers should run `render_wav` and `Playback::start_wav`
//! on a background thread. This is a lightweight preview synthesizer, not a soundfont.

use super::{Song, pitch_to_midi};
use std::{f64::consts::PI, fs, path::PathBuf, process::Child};
#[cfg(target_os = "macos")]
use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
    process::{Command, Stdio},
};

const RATE: usize = 44_100;
const MAX_SECONDS: f64 = 360.0;
const MAX_EVENTS: usize = 10_000;
const MAX_TRACKS: usize = 32;
const MAX_SAMPLE_WORK: usize = 150_000_000;

/// Render a stereo, 16-bit PCM WAV. Invalid timing or excessive work is reported to the caller.
pub fn render_wav(song: &Song) -> Result<Vec<u8>, String> {
    if song.version != 1 {
        return Err("Unsupported song version".into());
    }
    if !song.tempo.is_finite() || !(20.0..=400.0).contains(&song.tempo) {
        return Err("Tempo must be between 20 and 400 BPM".into());
    }
    let meter: Vec<_> = song.meter.split('/').collect();
    let (beats, denominator) = match meter.as_slice() {
        [a, b] => (a.trim().parse::<u32>().ok(), b.trim().parse::<u32>().ok()),
        _ => (None, None),
    };
    let (beats, denominator) = match (beats, denominator) {
        (Some(a @ 1..=32), Some(b @ (1 | 2 | 4 | 8 | 16))) => (f64::from(a), f64::from(b)),
        _ => return Err("Invalid meter".into()),
    };
    if song.tracks.len() > MAX_TRACKS
        || song.notes.len().saturating_add(song.chords.len()) > MAX_EVENTS
        || song.sections.len() > MAX_EVENTS
    {
        return Err("Song contains too many tracks or events to render".into());
    }
    let bars = song
        .sections
        .iter()
        .map(|s| s.start_bar.saturating_add(s.bars.saturating_sub(1)))
        .chain(song.notes.iter().map(|n| n.bar))
        .chain(song.chords.iter().map(|c| c.bar))
        .max()
        .unwrap_or(0);
    let seconds_per_beat = 60.0 / song.tempo * 4.0 / denominator;
    let end_beat = song
        .notes
        .iter()
        .filter_map(|n| {
            let start = position(n.bar, n.beat, beats)?;
            (n.duration.is_finite()
                && n.duration > 0.0
                && n.pitch.as_deref().and_then(pitch_to_midi).is_some())
            .then_some(start + n.duration)
        })
        .fold(f64::from(bars) * beats, f64::max);
    let duration = end_beat * seconds_per_beat;
    if !duration.is_finite() || duration > MAX_SECONDS {
        return Err(format!(
            "Song exceeds the {MAX_SECONDS:.0}-second preview limit"
        ));
    }
    let samples = (duration * RATE as f64).ceil() as usize;
    let mut mix = vec![0.0_f32; samples * 2];
    let solo = song.tracks.iter().any(|t| t.solo && !t.mute);
    let mut work = 0usize;
    let mut chords: Vec<(f64, Vec<u8>, u8)> = song
        .chords
        .iter()
        .filter_map(|c| {
            let pitches = chord_pitches(&c.symbol)?;
            let bass = c
                .symbol
                .split_once('/')
                .and_then(|(_, b)| pitch_class(b))
                .map_or(pitches[0] - 12, |(root, _)| 48 + root.rem_euclid(12) as u8);
            Some((position(c.bar, c.beat, beats)?, pitches, bass))
        })
        .collect();
    chords.sort_by(|a, b| a.0.total_cmp(&b.0));
    for track in &song.tracks {
        if track.mute || (solo && !track.solo) {
            continue;
        }
        let volume = if track.volume.is_finite() {
            track.volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if volume == 0.0 {
            continue;
        }
        let pan = track
            .extra
            .get("pan")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
            .clamp(-1.0, 1.0);
        let angle = (pan + 1.0) * PI / 4.0;
        let gains = (angle.cos() as f32, angle.sin() as f32);
        let mut add = |start: f64, length: f64, pitch: u8, drum: bool| -> Result<(), String> {
            if !start.is_finite() || !length.is_finite() || start < 0.0 || length <= 0.0 {
                return Ok(());
            }
            let first = (start * seconds_per_beat * RATE as f64) as usize;
            let last = ((start + length).min(end_beat) * seconds_per_beat * RATE as f64) as usize;
            let last = last.min(samples);
            if first >= last {
                return Ok(());
            }
            work = work.saturating_add(last - first);
            if work > MAX_SAMPLE_WORK {
                return Err("Song is too complex to render".into());
            }
            synth(
                &mut mix[first * 2..last * 2],
                pitch,
                track.instrument,
                volume as f32,
                drum,
                gains,
            );
            Ok(())
        };
        match track.part.to_ascii_lowercase().as_str() {
            "melody" | "voice" | "vocal" | "vocals" => {
                for n in &song.notes {
                    if let (Some(start), Some(pitch)) = (
                        position(n.bar, n.beat, beats),
                        n.pitch.as_deref().and_then(pitch_to_midi),
                    ) {
                        add(start, n.duration, pitch, false)?;
                    }
                }
            }
            "chord" | "chords" | "accompaniment" | "bass" => {
                for (i, (start, pitches, bass)) in chords.iter().enumerate() {
                    let end = chords
                        .get(i + 1)
                        .map_or(end_beat, |next| next.0)
                        .min(end_beat);
                    if end <= *start {
                        continue;
                    }
                    match track.part.to_ascii_lowercase().as_str() {
                        "bass" => add(*start, end - start, *bass, false)?,
                        "accompaniment" => {
                            let mut beat = *start;
                            while beat < end {
                                for &p in pitches {
                                    add(beat, (end - beat).min(0.7), p, false)?;
                                }
                                beat += 1.0;
                            }
                        }
                        _ => {
                            for &p in pitches {
                                add(*start, end - start, p, false)?;
                            }
                        }
                    }
                }
            }
            "drums" | "drum" | "percussion" => {
                if track.extra.contains_key("steps") {
                    let pattern = track.drum_steps();
                    for bar in 0..bars {
                        for (row, pitch) in [36, 38, 42].into_iter().enumerate() {
                            for (step, &enabled) in pattern[row].iter().enumerate() {
                                if enabled {
                                    add(
                                        f64::from(bar) * beats + step as f64 * beats / 16.0,
                                        0.22,
                                        pitch,
                                        true,
                                    )?;
                                }
                            }
                        }
                    }
                } else {
                    let mut beat = 0.0;
                    while beat < end_beat {
                        let index = beat as usize % beats as usize;
                        add(
                            beat,
                            0.22,
                            if index == 0 {
                                36
                            } else if index.is_multiple_of(2) {
                                38
                            } else {
                                42
                            },
                            true,
                        )?;
                        beat += 1.0;
                    }
                }
            }
            _ => {}
        }
    }
    let data_len = (samples * 4) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&(RATE as u32).to_le_bytes());
    wav.extend_from_slice(&((RATE * 4) as u32).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in mix {
        wav.extend_from_slice(&((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
    }
    Ok(wav)
}

fn position(bar: u32, beat: f64, beats: f64) -> Option<f64> {
    (bar > 0 && beat.is_finite() && beat >= 1.0 && beat < beats + 1.0)
        .then_some(f64::from(bar.saturating_sub(1)) * beats + beat - 1.0)
}

fn pitch_class(text: &str) -> Option<(i32, usize)> {
    let mut chars = text.chars();
    let base = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    match chars.next() {
        Some('#') => Some((base + 1, 2)),
        Some('b') => Some((base - 1, 2)),
        Some('♭') => Some((base - 1, 4)),
        _ => Some((base, 1)),
    }
}
pub(crate) fn chord_pitches(symbol: &str) -> Option<Vec<u8>> {
    let (root, used) = pitch_class(symbol)?;
    let rest = symbol.get(used..)?.split('/').next()?;
    let intervals: &[i32] = if rest.starts_with("dim") {
        &[0, 3, 6]
    } else if rest.starts_with("aug") || rest.starts_with('+') {
        &[0, 4, 8]
    } else if rest.starts_with("sus2") {
        &[0, 2, 7]
    } else if rest.starts_with("sus") {
        &[0, 5, 7]
    } else if rest.starts_with('m') && !rest.starts_with("maj") {
        &[0, 3, 7]
    } else {
        &[0, 4, 7]
    };
    let base = 60 + root.rem_euclid(12);
    let mut result: Vec<u8> = intervals.iter().map(|i| (base + i) as u8).collect();
    if rest.contains('7') {
        result.push(
            (base
                + if rest.starts_with("maj") || rest.starts_with("M7") {
                    11
                } else {
                    10
                }) as u8,
        );
    }
    Some(result)
}
fn synth(
    output: &mut [f32],
    pitch: u8,
    instrument: u8,
    volume: f32,
    drum: bool,
    gains: (f32, f32),
) {
    let frequency = 440.0 * 2f64.powf((f64::from(pitch) - 69.0) / 12.0);
    let len = output.len() / 2;
    for (i, frame) in output.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let t = i as f64 / RATE as f64;
        let attack = (t / 0.012).min(1.0);
        let release = ((len - i) as f64 / (RATE as f64 * 0.035)).min(1.0);
        let phase = 2.0 * PI * frequency * t;
        let wave = if drum {
            let noise = (((i as u32)
                .wrapping_mul(1_664_525)
                .wrapping_add(u32::from(pitch).wrapping_mul(1_013_904_223)))
                >> 16) as f64
                / 32768.0
                - 1.0;
            if pitch == 36 {
                (2.0 * PI * (95.0 * t - 120.0 * t * t)).sin()
            } else {
                noise
            }
        } else {
            match instrument / 8 {
                0..=2 => phase.sin() * 0.75 + (phase * 2.0).sin() * 0.25,
                3..=5 => (phase.sin() + (phase * 3.0).sin() / 3.0) * 0.7,
                6..=9 => phase.sin().signum() * 0.65,
                _ => phase.sin() * 0.65 + (phase * 2.0).sin() * 0.2 + (phase * 3.0).sin() * 0.15,
            }
        };
        let decay = if drum {
            (-t * 16.0).exp()
        } else if instrument < 40 {
            (-t * 1.4).exp() * 0.65 + 0.35
        } else {
            1.0
        };
        let sample = (wave * attack * release * decay * f64::from(volume) * 0.17) as f32;
        frame[0] += sample * gains.0;
        frame[1] += sample * gains.1;
    }
}

#[cfg(target_os = "macos")]
fn create_preview_file(path: &std::path::Path) -> Result<fs::File, String> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("Cannot create preview: {e}"))
}

/// A running native preview. Dropping it stops playback and removes its temporary WAV.
pub struct Playback {
    child: Child,
    path: PathBuf,
}
impl Playback {
    pub fn start_wav(wav: &[u8]) -> Result<Self, String> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = wav;
            Err("Song preview is currently available on macOS only".into())
        }
        #[cfg(target_os = "macos")]
        {
            let path =
                std::env::temp_dir().join(format!("rushdino-song-{}.wav", uuid::Uuid::new_v4()));
            let mut file = create_preview_file(&path)?;
            let result = (|| {
                file.write_all(wav)
                    .map_err(|e| format!("Cannot write preview: {e}"))?;
                Command::new("/usr/bin/afplay")
                    .arg(&path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| format!("Cannot start preview: {e}"))
            })();
            match result {
                Ok(child) => Ok(Self { child, path }),
                Err(e) => {
                    let _ = fs::remove_file(&path);
                    Err(e)
                }
            }
        }
    }
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.path);
    }
    /// Returns whether playback finished successfully; reports process failures.
    pub fn try_finished(&mut self) -> Result<bool, String> {
        match self
            .child
            .try_wait()
            .map_err(|e| format!("Cannot check preview: {e}"))?
        {
            None => Ok(false),
            Some(status) if status.success() => Ok(true),
            Some(status) => Err(format!("Preview failed: {status}")),
        }
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> Song {
        Song::parse(r#"{"format":"rushdino.song","tempo":120,"meter":"4/4","sections":[{"name":"Verse","startBar":1,"bars":1}],"notes":[{"bar":1,"beat":1,"pitch":"A4","duration":1}],"chords":[{"bar":1,"beat":1,"symbol":"Am"}],"tracks":[{"part":"melody"},{"part":"chords"},{"part":"bass"},{"part":"accompaniment"},{"part":"drums"}]}"#).unwrap()
    }
    fn audible(wav: &[u8]) -> bool {
        wav[44..].iter().any(|byte| *byte != 0)
    }

    #[test]
    fn wav_tracks_respect_mix_and_meter() {
        let mut song = song();
        let wav = render_wav(&song).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + RATE * 2 * 4);
        assert!(audible(&wav));
        for track in &mut song.tracks {
            track.mute = true;
        }
        assert!(!audible(&render_wav(&song).unwrap()));
        for index in 0..song.tracks.len() {
            song.tracks[index].mute = false;
            song.tracks[index].solo = true;
            assert!(audible(&render_wav(&song).unwrap()));
            song.tracks[index].solo = false;
        }
    }
    #[test]
    fn stereo_pan_solo_volume_and_note_tail() {
        let mut song = song();
        song.tracks[0].solo = true;
        song.tracks[0]
            .extra
            .insert("pan".into(), serde_json::json!(-1.0));
        song.notes[0].beat = 4.0;
        song.notes[0].duration = 2.0;
        let wav = render_wav(&song).unwrap();
        assert_eq!(wav.len(), 44 + RATE * 4 * 5 / 2);
        let mut left = 0u64;
        let mut right = 0u64;
        for frame in wav[44..].as_chunks::<4>().0 {
            left += i16::from_le_bytes([frame[0], frame[1]]).unsigned_abs() as u64;
            right += i16::from_le_bytes([frame[2], frame[3]]).unsigned_abs() as u64;
        }
        assert!(left > 0);
        assert_eq!(right, 0);
        song.tracks[0].volume = 0.0;
        assert!(!audible(&render_wav(&song).unwrap()));
        song.tracks[0].solo = false;
        assert!(audible(&render_wav(&song).unwrap()));
    }
    #[test]
    fn edited_drum_steps_change_the_rendered_mix() {
        let mut song = song();
        for track in &mut song.tracks {
            track.mute = true;
        }
        let drums = &mut song.tracks[4];
        drums.mute = false;
        drums.extra.insert("steps".into(), serde_json::json!({"kick": vec![false; 16], "snare": vec![false; 16], "hat": vec![false; 16]}));
        assert!(!audible(&render_wav(&song).unwrap()));
        let mut steps = [false; 16];
        steps[4] = true;
        song.tracks[4].extra["steps"]["kick"] = serde_json::json!(steps);
        let wav = render_wav(&song).unwrap();
        assert!(audible(&wav));
        assert!(wav[44..44 + RATE * 4 / 2].iter().all(|b| *b == 0));
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn playback_reports_lifecycle_and_removes_private_file() {
        use std::os::unix::fs::PermissionsExt;
        let path =
            std::env::temp_dir().join(format!("rushdino-audio-test-{}.wav", uuid::Uuid::new_v4()));
        let file = create_preview_file(&path).unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        drop(file);
        let child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut playback = Playback {
            child,
            path: path.clone(),
        };
        assert!(!playback.try_finished().unwrap());
        drop(playback.child.stdin.take());
        assert!(playback.child.wait().unwrap().success());
        assert!(playback.try_finished().unwrap());
        drop(playback);
        assert!(!path.exists());

        let path =
            std::env::temp_dir().join(format!("rushdino-audio-test-{}.wav", uuid::Uuid::new_v4()));
        drop(create_preview_file(&path).unwrap());
        let child = Command::new("/usr/bin/false").spawn().unwrap();
        let mut playback = Playback {
            child,
            path: path.clone(),
        };
        assert!(!playback.child.wait().unwrap().success());
        assert!(playback.try_finished().is_err());
        playback.stop();
        assert!(!path.exists());

        let path =
            std::env::temp_dir().join(format!("rushdino-audio-test-{}.wav", uuid::Uuid::new_v4()));
        drop(create_preview_file(&path).unwrap());
        let child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut playback = Playback {
            child,
            path: path.clone(),
        };
        playback.stop();
        assert!(playback.child.try_wait().unwrap().is_some());
        assert!(!path.exists());
    }
    #[test]
    fn fractional_last_beat_matches_song_duration() {
        let mut song = song();
        song.meter = "6/8".into();
        song.notes[0].beat = 6.5;
        song.notes[0].duration = 2.0;
        let wav = render_wav(&song).unwrap();
        assert_eq!(song.duration_secs(), 1.875);
        assert_eq!(wav.len(), 44 + (1.875 * RATE as f64).ceil() as usize * 4);
        assert!(audible(&wav[44 + RATE * 4..]));
    }
    #[test]
    fn rejects_excessive_or_invalid_timing() {
        let mut song = song();
        song.sections[0].bars = u32::MAX;
        assert!(render_wav(&song).is_err());
        song.sections[0].bars = 1;
        song.tempo = 0.0;
        assert!(render_wav(&song).is_err());
        song.tempo = 120.0;
        song.meter = "4/0".into();
        assert!(render_wav(&song).is_err());
    }
}
