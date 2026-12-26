//! Bounded-memory visual summaries of a staged media file.
use std::{
    io::{BufReader, Read},
    path::Path,
    process::Stdio,
    sync::Arc,
};

use gpui::RenderImage;

use super::{MEDIA_FORMATS, SOUND_FORMATS, tool};

const WIDTH: u32 = 112;
const HEIGHT: u32 = 64;
const PICTURE_COUNT: u64 = 6;
const BARS: usize = 192;
const SAMPLE_RATE: u64 = 8_000;

pub struct Strip {
    pub pictures: Vec<Arc<RenderImage>>,
    pub peaks: Vec<f32>,
}

/// Analyze a local staged source. Call from a background worker: decoding may take time.
pub fn analyze(path: &Path, duration_us: u64) -> Result<Strip, String> {
    Ok(Strip {
        pictures: pictures(path, duration_us, PICTURE_COUNT)?,
        peaks: waveform(path, duration_us, BARS),
    })
}

/// `count` small pictures along the length of a video.
pub fn pictures(
    path: &Path,
    duration_us: u64,
    count: u64,
) -> Result<Vec<Arc<RenderImage>>, String> {
    if duration_us == 0 {
        return Err("Media duration is zero".into());
    }
    let mut pictures = Vec::with_capacity(count as usize);
    for index in 0..count {
        // Sample the middle of each interval, avoiding a possibly empty last frame.
        let offset = (duration_us as u128 * (2 * index + 1) as u128) / (2 * count) as u128;
        let seconds = format!("{:.6}", offset as f64 / 1_000_000.0);
        let output = tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-threads",
                "1",
                "-filter_threads",
                "1",
                "-protocol_whitelist",
                "file,pipe",
                "-format_whitelist",
                MEDIA_FORMATS,
                "-ss",
                &seconds,
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-vf",
                "scale=112:64:force_original_aspect_ratio=increase,crop=112:64,setsar=1",
                "-pix_fmt",
                "bgra",
                "-threads",
                "1",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stderr(Stdio::null())
            .output()
            .map_err(|error| format!("Could not start ffmpeg: {error}"))?;
        if output.status.success()
            && let Some(buffer) = image::RgbaImage::from_raw(WIDTH, HEIGHT, output.stdout)
        {
            pictures.push(Arc::new(RenderImage::new([image::Frame::new(buffer)])));
        }
    }
    if pictures.is_empty() {
        return Err("Could not decode media thumbnails".into());
    }
    Ok(pictures)
}

/// Loudness over the length of the sound in `bars` steps, 0 to 1 of the loudest; empty for
/// silence or no sound.
pub fn waveform(path: &Path, duration_us: u64, bars: usize) -> Vec<f32> {
    let duration = format!("{:.6}", duration_us as f64 / 1_000_000.0);
    let mut child = match tool("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            SOUND_FORMATS,
            "-i",
        ])
        .arg(path)
        .args([
            "-map", "0:a:0", "-vn", "-t", &duration, "-ac", "1", "-ar", "8000", "-f", "f32le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return Vec::new(),
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    };
    let total_samples = (duration_us as u128 * SAMPLE_RATE as u128 / 1_000_000).max(1);
    let mut reader = BufReader::new(stdout);
    let mut bytes = [0_u8; 4];
    let mut peaks = vec![0_f32; bars];
    let mut sample = 0_u128;
    while reader.read_exact(&mut bytes).is_ok() {
        let value = f32::from_le_bytes(bytes).abs();
        if value.is_finite() {
            let bin = (sample * bars as u128 / total_samples).min((bars - 1) as u128) as usize;
            peaks[bin] = peaks[bin].max(value);
        }
        sample += 1;
    }
    if !child.wait().is_ok_and(|status| status.success()) {
        return Vec::new();
    }
    to_loudest(peaks)
}

/// Bars as shares of the loudest one; none for silence.
pub(crate) fn to_loudest(mut peaks: Vec<f32>) -> Vec<f32> {
    let max = peaks.iter().copied().fold(0.0_f32, f32::max);
    if max <= 0.000_001 {
        return Vec::new();
    }
    for peak in &mut peaks {
        *peak = (*peak / max).min(1.0);
    }
    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> bool {
        tool("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn generated_media_produces_images_and_timed_audio_peaks() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.mp4");
        // First half silence, second half tone: bins should preserve time order.
        let status = tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x180:rate=10:duration=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=8000:duration=2",
                "-af",
                "volume=enable='lt(t,1)':volume=0",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
                "-shortest",
                "-y",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let strip = analyze(&path, 2_000_000).unwrap();
        assert_eq!(strip.pictures.len(), 6);
        assert!(
            strip
                .pictures
                .iter()
                .all(|image| image.size(0) == gpui::size(WIDTH.into(), HEIGHT.into()))
        );
        assert_eq!(strip.peaks.len(), BARS);
        assert!(strip.peaks[..80].iter().all(|p| *p < 0.05));
        assert!(strip.peaks[110..].iter().any(|p| *p > 0.9));
        assert!(strip.peaks.iter().all(|p| (0.0..=1.0).contains(p)));
    }

    #[test]
    fn no_audio_and_bad_inputs_are_handled() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("silent.mp4");
        let status = tool("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=blue:size=160x90:rate=10:duration=1",
                "-c:v",
                "mpeg4",
                "-y",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(analyze(&path, 1_000_000).unwrap().peaks.is_empty());
        assert!(analyze(&path, 0).is_err());
        assert!(analyze(&dir.path().join("missing.mp4"), 1_000_000).is_err());
    }
}
