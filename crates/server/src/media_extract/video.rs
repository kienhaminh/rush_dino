//! Frame extraction from one immutable, already authorized video.
use std::{path::Path, time::Duration};

use image::{imageops, DynamicImage, ImageFormat, RgbImage};
use rushdino_common::{models::ToolImage, AppError, Result};

use super::{
    encode_tool_image, read_bounded_file, run_bounded, MAX_IMAGE_FILE, MAX_IMAGE_SIDE,
    MAX_VIDEO_FILE, TOO_LARGE, UNAVAILABLE,
};

// Exclude playlists, concat and other demuxers that can open additional files. ffprobe
// also serves audio attachments, so it needs the audio container formats as well.
pub(super) const MEDIA_FORMATS: &str = "mov,matroska,avi,mpegts,mp3,wav,flac,aiff,aac,ogg";

async fn frame_png(
    input: &Path,
    output: &Path,
    seconds: f64,
    filter: &str,
) -> std::result::Result<Vec<u8>, &'static str> {
    run_bounded(
        "ffmpeg",
        &[
            "-nostdin".as_ref(),
            "-v".as_ref(),
            "error".as_ref(),
            "-threads".as_ref(),
            "2".as_ref(),
            "-protocol_whitelist".as_ref(),
            "file".as_ref(),
            "-format_whitelist".as_ref(),
            MEDIA_FORMATS.as_ref(),
            "-ss".as_ref(),
            format!("{seconds:.6}").as_ref(),
            "-i".as_ref(),
            input.as_os_str(),
            "-map".as_ref(),
            "0:V:0".as_ref(),
            "-frames:v".as_ref(),
            "1".as_ref(),
            "-vf".as_ref(),
            filter.as_ref(),
            "-f".as_ref(),
            "image2pipe".as_ref(),
            "-vcodec".as_ref(),
            "png".as_ref(),
            "-".as_ref(),
        ],
        output,
        None,
        30,
        (MAX_IMAGE_FILE + 1) as u64,
    )
    .await?;
    let png = read_bounded_file(output, MAX_IMAGE_FILE)?;
    if png.is_empty() {
        return Err("No frame at this timestamp.");
    }
    Ok(png)
}

/// Single-frame previews retain their historical fallback and report the time actually used.
pub(crate) async fn extract_video_frame_png(
    bytes: &[u8],
    frame_sec: Option<f64>,
) -> std::result::Result<(Vec<u8>, f64), &'static str> {
    if bytes.len() > MAX_VIDEO_FILE {
        return Err(TOO_LARGE);
    }
    let dir = tempfile::tempdir().map_err(|_| UNAVAILABLE)?;
    let input = dir.path().join("input.media");
    let output = dir.path().join("frame.png");
    std::fs::write(&input, bytes).map_err(|_| UNAVAILABLE)?;
    let requested = frame_sec.unwrap_or(0.0).max(0.0);
    if requested > 0.0 {
        if let Ok(png) = frame_png(&input, &output, requested, "null").await {
            return Ok((png, requested));
        }
    }
    frame_png(&input, &output, 0.0, "null")
        .await
        .map(|png| (png, 0.0))
        .map_err(|_| "Video frame extraction requires ffmpeg.")
}

pub(crate) struct FrameSheet<'a> {
    pub times: &'a [f64],
    pub columns: u32,
}

impl<'a> FrameSheet<'a> {
    pub fn requested(frame_sec: Option<f64>, times: Option<&'a [f64]>) -> Result<Option<Self>> {
        let Some(times) = times else {
            return Ok(None);
        };
        if frame_sec.is_some() {
            return Err(AppError::Validation(
                "Choose frame_sec or frame_times.".into(),
            ));
        }
        if !(1..=12).contains(&times.len()) || times.iter().any(|t| !t.is_finite() || *t < 0.0) {
            return Err(AppError::Validation(
                "frame_times must contain 1 to 12 nonnegative timestamps in seconds.".into(),
            ));
        }
        let columns = (times.len() as f64).sqrt().ceil() as u32;
        Ok(Some(Self { times, columns }))
    }

    pub async fn render(&self, bytes: &[u8]) -> Result<ToolImage> {
        if bytes.len() > MAX_VIDEO_FILE {
            return Err(AppError::Validation(TOO_LARGE.into()));
        }
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("input.media");
        let output = dir.path().join("frame.png");
        tokio::fs::write(&input, bytes).await?;

        // Bound the entire sheet, including all seeks. A missing frame fails the sheet
        // rather than inserting the first frame under a different timestamp.
        let columns = self.columns;
        let side = (MAX_IMAGE_SIDE - (columns - 1) * GAP) / columns;
        let filter =
            format!("scale='min({side},iw)':'min({side},ih)':force_original_aspect_ratio=decrease");
        let mut frames = Vec::with_capacity(self.times.len());
        tokio::time::timeout(Duration::from_secs(30), async {
            for &time in self.times {
                let png = frame_png(&input, &output, time, &filter)
                    .await
                    .map_err(|err| {
                        AppError::Validation(format!("Video frame at {time}s: {err}"))
                    })?;
                frames.push(png);
            }
            Ok::<_, AppError>(())
        })
        .await
        .map_err(|_| AppError::Validation("Video frame extraction timed out.".into()))??;
        tokio::task::spawn_blocking(move || compose(frames, columns))
            .await
            .map_err(|err| AppError::Agent(format!("Video worker failed: {err}")))?
    }
}

const GAP: u32 = 2;

fn compose(frames: Vec<Vec<u8>>, columns: u32) -> Result<ToolImage> {
    let rows = (frames.len() as u32).div_ceil(columns);
    let mut sheet = None;
    for (index, png) in (0u32..).zip(frames) {
        let frame = image::load_from_memory_with_format(&png, ImageFormat::Png)
            .map_err(|err| AppError::Validation(format!("Invalid video frame: {err}")))?
            .into_rgb8();
        let (width, height) = frame.dimensions();
        let size = (columns * (width + GAP) - GAP, rows * (height + GAP) - GAP);
        let sheet = sheet.get_or_insert_with(|| RgbImage::new(size.0, size.1));
        if sheet.dimensions() != size {
            return Err(AppError::Validation(
                "Video frame dimensions changed.".into(),
            ));
        }
        let x = (index % columns) * (width + GAP);
        let y = (index / columns) * (height + GAP);
        imageops::replace(sheet, &frame, x.into(), y.into());
    }
    let sheet = sheet.ok_or_else(|| AppError::Validation("Missing video frames.".into()))?;
    encode_tool_image(DynamicImage::ImageRgb8(sheet))
}
