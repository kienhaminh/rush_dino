//! A sound file: how long it is, the shape of its sound, its cover, and playing it from any
//! moment. ffmpeg does the reading; a Mac without it falls back on the tools it ships with.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
    process::{Child, Stdio},
};

use image::RgbaImage;

use super::super::video_media::{self, SOUND_FORMATS, strip, tool};

/// A file may name others inside itself; only the file asked for is read.
const LOCAL_ONLY: [&str; 4] = [
    "-protocol_whitelist",
    "file,pipe",
    "-format_whitelist",
    SOUND_FORMATS,
];
/// Bars the shape is measured in, more than any page draws.
const SHAPE_BARS: usize = 480;

pub struct Sound {
    pub seconds: f64,
    /// Loudness over time, each bar 0 to 1 of the loudest.
    pub shape: Vec<f32>,
    /// The picture stored in the file, if it has one.
    pub cover: Option<RgbaImage>,
    pub bytes: u64,
    /// The sound as plain samples, for the Mac's own player, which can only start at the top.
    plain: Option<Plain>,
    path: PathBuf,
}

/// Mono 16-bit samples decoded by the Mac's own converter.
struct Plain {
    rate: u32,
    samples: Vec<i16>,
}

/// Reads the sound at `path`.
pub fn read(path: &Path) -> Result<Sound, String> {
    let bytes = std::fs::metadata(path)
        .map_err(|e| format!("Could not read the sound: {e}"))?
        .len();
    let found = |seconds, shape, cover, plain| Sound {
        seconds,
        shape,
        cover,
        bytes,
        plain,
        path: path.to_owned(),
    };
    match video_media::sound_seconds(path) {
        Ok(seconds) => {
            let duration_us = (seconds * 1_000_000.0) as u64;
            let shape = strip::waveform(path, duration_us, SHAPE_BARS);
            Ok(found(seconds, shape, cover(path), None))
        }
        Err(error) => {
            let plain = convert(path).ok_or(error)?;
            let seconds = plain.samples.len() as f64 / f64::from(plain.rate);
            let shape = shape_of(&plain.samples, SHAPE_BARS);
            Ok(found(seconds, shape, None, Some(plain)))
        }
    }
}

/// The Mac's own converter, for a Mac without ffmpeg.
#[cfg(target_os = "macos")]
fn convert(path: &Path) -> Option<Plain> {
    let dir = tempfile::tempdir().ok()?;
    let wav = dir.path().join("sound.wav");
    let done = std::process::Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@22050", "-c", "1"])
        .arg(path)
        .arg(&wav)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    done.success()
        .then(|| samples_of(&std::fs::read(&wav).ok()?))?
}

#[cfg(not(target_os = "macos"))]
fn convert(_: &Path) -> Option<Plain> {
    None
}

/// The samples of a mono 16-bit WAV.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn samples_of(wav: &[u8]) -> Option<Plain> {
    let number = |at: usize| Some(u32::from_le_bytes(wav.get(at..at + 4)?.try_into().ok()?));
    let (mut at, mut rate) = (12, None);
    loop {
        let (name, size) = (wav.get(at..at + 4)?, number(at + 4)? as usize);
        let body = at + 8;
        match name {
            b"fmt " => rate = number(body + 4),
            b"data" => {
                let data = &wav[body..wav.len().min(body + size)];
                return Some(Plain {
                    rate: rate.filter(|rate| *rate > 0)?,
                    samples: data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|two| i16::from_le_bytes(*two))
                        .collect(),
                });
            }
            _ => {}
        }
        // A chunk of odd length is padded to an even one.
        at = body + size + size % 2;
    }
}

/// The samples as a mono 16-bit WAV.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn wav_of(rate: u32, samples: &[i16]) -> Vec<u8> {
    let size = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + samples.len() * 2);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    wav
}

fn shape_of(samples: &[i16], bars: usize) -> Vec<f32> {
    let mut shape = vec![0.0_f32; bars];
    for (ix, sample) in samples.iter().enumerate() {
        let bar = &mut shape[ix * bars / samples.len().max(1)];
        *bar = bar.max(f32::from(sample.unsigned_abs()));
    }
    strip::to_loudest(shape)
}

/// The picture stored in a music file.
fn cover(path: &Path) -> Option<RgbaImage> {
    let out = tool("ffmpeg")
        .args(["-v", "error", "-nostdin"])
        .args(LOCAL_ONLY)
        .arg("-i")
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let cover = image::load_from_memory(&out.stdout).ok()?;
    // A cover is shown a hand wide at most.
    Some(cover.thumbnail(800, 800).into_rgba8())
}

/// The sound playing now. Dropping it stops the sound.
pub struct Playing {
    child: Child,
    _copy: Option<tempfile::NamedTempFile>,
}

impl Playing {
    /// Starts `sound` at `from` seconds in.
    pub fn start(sound: &Sound, from: f64) -> Result<Self, String> {
        let (mut command, copy) = match &sound.plain {
            None => {
                let mut command = tool("ffplay");
                command
                    .args(["-v", "error", "-nodisp", "-autoexit", "-vn"])
                    .args(LOCAL_ONLY)
                    .arg("-ss")
                    .arg(format!("{from:.3}"))
                    .arg(&sound.path);
                (command, None)
            }
            Some(plain) => {
                let from = ((from * f64::from(plain.rate)) as usize).min(plain.samples.len());
                let mut copy = tempfile::Builder::new()
                    .prefix("rushdino-sound-")
                    .suffix(".wav")
                    .tempfile()
                    .map_err(|e| format!("Could not play the sound: {e}"))?;
                std::io::Write::write_all(&mut copy, &wav_of(plain.rate, &plain.samples[from..]))
                    .map_err(|e| format!("Could not play the sound: {e}"))?;
                let mut command = std::process::Command::new("/usr/bin/afplay");
                command.arg(copy.path());
                (command, Some(copy))
            }
        };
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not play the sound: {e}"))?;
        Ok(Self { child, _copy: copy })
    }

    /// Whether it played to its end; an error when the player gave up.
    pub fn ended(&mut self) -> Result<bool, String> {
        match self.child.try_wait() {
            Ok(None) => Ok(false),
            Ok(Some(status)) if status.success() => Ok(true),
            Ok(Some(_)) => {
                let mut said = String::new();
                if let Some(mut out) = self.child.stderr.take() {
                    let _ = out.read_to_string(&mut said);
                }
                let said = said.lines().last().unwrap_or("The player stopped.");
                Err(format!("Could not play the sound: {said}"))
            }
            Err(e) => Err(format!("Could not play the sound: {e}")),
        }
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: a chunk before the samples shifts them, the rate is lost, or the last
    // samples are cut.
    #[test]
    fn samples_come_back_from_a_wav_as_they_went_in() {
        let samples = [0, 1000, -1000, i16::MAX, i16::MIN];
        let wav = wav_of(22_050, &samples);
        let read = samples_of(&wav).unwrap();
        assert_eq!((read.rate, read.samples.as_slice()), (22_050, &samples[..]));

        let mut padded = wav[..36].to_vec();
        padded.extend(b"LIST\x03\x00\x00\x00abc\x00");
        padded.extend(&wav[36..]);
        assert_eq!(samples_of(&padded).unwrap().samples, samples);
        assert!(samples_of(b"RIFF").is_none());
    }

    // Failure cases: a quiet recording draws as a flat line, or the bars lose their order.
    #[test]
    fn the_shape_follows_the_sound_and_fills_its_height() {
        let quiet: Vec<i16> = (0..1000).map(|n| if n < 500 { 0 } else { 60 }).collect();
        let shape = shape_of(&quiet, 10);
        assert!(shape[..5].iter().all(|bar| *bar == 0.0));
        assert!(shape[5..].iter().all(|bar| *bar == 1.0));
        assert!(shape_of(&[0; 100], 10).is_empty(), "silence has no shape");
    }

    #[test]
    fn a_sound_file_tells_its_length_and_shape() {
        if tool("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .status()
            .is_err()
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        let tone: Vec<i16> = (0..44_100)
            .map(|n| ((n as f32 * 0.06).sin() * 12_000.0) as i16)
            .collect();
        std::fs::write(&path, wav_of(22_050, &tone)).unwrap();
        let sound = read(&path).unwrap();
        assert!((sound.seconds - 2.0).abs() < 0.05, "{}", sound.seconds);
        assert_eq!(sound.shape.len(), SHAPE_BARS);
        assert!(sound.cover.is_none());
        assert!(read(&dir.path().join("gone.mp3")).is_err());
    }
}
