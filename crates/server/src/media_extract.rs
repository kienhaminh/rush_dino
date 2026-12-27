//! Shared bounded media classification, rendering, probing, audio decoding, and extraction.
use std::{
    io::{Cursor, Read, Write},
    path::Path,
    process::Stdio,
    time::Duration,
};

use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use rushdino_agent::media::documents::{
    self, DocumentKind, MAX_OFFICE_INPUT_BYTES, MAX_PDF_INPUT_BYTES,
};
use rushdino_common::{models::ToolImage, AppError, Result};
use serde_json::{json, Value};

mod video;
pub(crate) use video::{extract_video_frame_png, FrameSheet};

pub const MAX_IMAGE_FILE: usize = 16 * 1024 * 1024;
pub const MAX_IMAGE_PAYLOAD: usize = 2 * 1024 * 1024;
pub const MAX_IMAGE_SIDE: u32 = 1600;
pub const MAX_IMAGE_PIXELS: u64 = 24_000_000;
pub const MAX_AUDIO_FILE: usize = 25 * 1024 * 1024;
pub const MAX_VIDEO_FILE: usize = 50 * 1024 * 1024;
pub const MAX_PDF_FILE: usize = MAX_PDF_INPUT_BYTES;
pub const MAX_OFFICE_FILE: usize = MAX_OFFICE_INPUT_BYTES;
const MAX_SUBPROCESS_OUTPUT: usize = 512 * 1024;

const UNAVAILABLE: &str = "Local extraction is not available for this file.";
const INVALID: &str = "Could not read this file.";
const TOO_LARGE: &str = "This file is too large to extract.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Text,
    Image,
    Pdf,
    Docx,
    Xlsx,
    Pptx,
    Audio,
    Video,
    Binary,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Binary => "binary",
        }
    }
}

fn extension(name: Option<&str>) -> Option<String> {
    name.and_then(|n| n.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase())
}

/// Classifies a file from its leading bytes, optional MIME type, and optional filename.
pub fn classify_bytes_and_name(head: &[u8], mime: Option<&str>, name: Option<&str>) -> MediaKind {
    let mime = mime
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let ext = extension(name);

    if documents::is_pdf_bytes(head) || mime == "application/pdf" || ext.as_deref() == Some("pdf") {
        return MediaKind::Pdf;
    }

    if matches!(
        image::guess_format(head),
        Ok(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif)
    ) || matches!(
        mime.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    ) || matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    ) {
        return MediaKind::Image;
    }

    match mime.as_str() {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            return MediaKind::Docx;
        }
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => {
            return MediaKind::Xlsx;
        }
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
            return MediaKind::Pptx;
        }
        m if m.starts_with("audio/") => return MediaKind::Audio,
        m if m.starts_with("video/") => return MediaKind::Video,
        m if m.starts_with("text/") => return MediaKind::Text,
        "application/json" | "application/xml" => return MediaKind::Text,
        _ => {}
    }

    if let Some(ext) = ext.as_deref() {
        match ext {
            "docx" => return MediaKind::Docx,
            "xlsx" => return MediaKind::Xlsx,
            "pptx" => return MediaKind::Pptx,
            "ogg" | "oga" | "opus" | "mp3" | "m4a" | "wav" | "flac" | "aac" => {
                return MediaKind::Audio;
            }
            "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" => return MediaKind::Video,
            "txt" | "md" | "csv" | "tsv" | "json" | "yaml" | "yml" | "toml" | "xml" | "html"
            | "htm" | "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "sh" | "sql" | "log"
            | "css" => return MediaKind::Text,
            _ => {}
        }
    }

    // Audio/video container signatures when no MIME/extension hint is available.
    if head.starts_with(b"OggS")
        || head.starts_with(b"ID3")
        || head.starts_with(b"fLaC")
        || (head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE")
    {
        return MediaKind::Audio;
    }
    if (head.len() >= 12 && &head[4..8] == b"ftyp")
        || head.starts_with(b"\x1a\x45\xdf\xa3")
        || (head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"AVI ")
    {
        return MediaKind::Video;
    }

    if !head.contains(&0) && is_probably_utf8_prefix(head) {
        return MediaKind::Text;
    }

    MediaKind::Binary
}

fn is_probably_utf8_prefix(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(err) => err.error_len().is_none() && err.valid_up_to() > 0,
    }
}

/// Decodes, validates, orientation-corrects, resizes, and re-encodes PNG/JPEG/WebP/GIF images
/// into a bounded [`ToolImage`] suitable for multimodal model input.
pub fn prepare_tool_image(data: Vec<u8>) -> Result<ToolImage> {
    if data.len() > MAX_IMAGE_FILE {
        return Err(AppError::Validation("Image exceeds 16 MiB".into()));
    }
    let invalid = |e: image::ImageError| AppError::Validation(format!("Invalid image: {e}"));
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif)
    ) {
        return Err(AppError::Validation(
            "Expected PNG, JPEG, WebP or GIF".into(),
        ));
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(invalid)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
        return Err(AppError::Validation(
            "Image exceeds 24 megapixels or is empty".into(),
        ));
    }
    let orientation = decoder.orientation().map_err(invalid)?;
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(invalid)?;
    img.apply_orientation(orientation);
    if w.max(h) > MAX_IMAGE_SIDE {
        img = img.thumbnail(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE);
    }
    encode_tool_image(img)
}

fn encode_tool_image(img: image::DynamicImage) -> Result<ToolImage> {
    let invalid = |e: image::ImageError| AppError::Validation(format!("Invalid image: {e}"));
    // Re-encode to discard metadata and keep transparent artwork when possible.
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).map_err(invalid)?;
    let mut out = out.into_inner();
    let mut mime_type = "image/png";
    if out.len() > MAX_IMAGE_PAYLOAD {
        out.clear();
        let rgb = img.to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode_image(&rgb)
            .map_err(invalid)?;
        mime_type = "image/jpeg";
    }
    if out.len() > MAX_IMAGE_PAYLOAD {
        return Err(AppError::Validation(
            "Preview exceeds 2 MiB. Crop the image and retry.".into(),
        ));
    }
    Ok(ToolImage {
        data: out.into(),
        mime_type,
        width: img.width(),
        height: img.height(),
    })
}

/// Runs an external local binary with no shell, cleared env, fixed PATH, CPU/file-size limits,
/// and a hard timeout.
pub(crate) async fn run_bounded(
    program: &str,
    args: &[&std::ffi::OsStr],
    stdout: &Path,
    stdin: Option<&Path>,
    seconds: u64,
    file_limit: u64,
) -> std::result::Result<(), &'static str> {
    let output = std::fs::File::create(stdout).map_err(|_| UNAVAILABLE)?;
    let input = match stdin {
        Some(path) => Stdio::from(std::fs::File::open(path).map_err(|_| INVALID)?),
        None => Stdio::null(),
    };
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("PATH", "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin")
        .stdin(input)
        .stdout(Stdio::from(output))
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    // SAFETY: After fork the child only passes initialized stack values to the
    // setrlimit syscall wrappers and reads errno. No allocation, locks or logging.
    unsafe {
        command.pre_exec(move || {
            let cpu = libc::rlimit {
                rlim_cur: seconds as libc::rlim_t,
                rlim_max: seconds as libc::rlim_t,
            };
            let size = libc::rlimit {
                rlim_cur: file_limit as libc::rlim_t,
                rlim_max: file_limit as libc::rlim_t,
            };
            if libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0
                || libc::setrlimit(libc::RLIMIT_FSIZE, &size) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|_| UNAVAILABLE)?;
    let status = match tokio::time::timeout(Duration::from_secs(seconds), child.wait()).await {
        Ok(status) => status.map_err(|_| INVALID)?,
        Err(_) => {
            let _ = child.kill().await;
            return Err("Local extraction timed out.");
        }
    };
    if !status.success() {
        return Err(INVALID);
    }
    Ok(())
}

pub(crate) fn read_bounded_file(
    path: &Path,
    limit: usize,
) -> std::result::Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take((limit + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| INVALID)?;
    if bytes.len() > limit {
        return Err(TOO_LARGE);
    }
    Ok(bytes)
}

/// Extracts text from a PDF, trying `pdftotext` first and always falling back to the pure-Rust
/// reader. Returns `(text, page_count)` where `text` may be empty for scanned PDFs.
pub async fn extract_pdf_text(
    bytes: &[u8],
    page: Option<u32>,
) -> std::result::Result<(String, Option<u32>), &'static str> {
    if bytes.len() > MAX_PDF_FILE {
        return Err(TOO_LARGE);
    }
    if !documents::is_pdf_bytes(bytes) {
        return Err(INVALID);
    }
    let page_count = documents::estimate_pdf_page_count(bytes);

    if let Ok(dir) = tempfile::tempdir() {
        let input = dir.path().join("input.pdf");
        let output = dir.path().join("output.txt");
        if std::fs::File::create(&input)
            .and_then(|mut f| f.write_all(bytes))
            .is_ok()
        {
            let page_str = page.map(|p| p.to_string());
            let mut args: Vec<&std::ffi::OsStr> = Vec::new();
            if let Some(ref p) = page_str {
                args.extend([
                    std::ffi::OsStr::new("-f"),
                    std::ffi::OsStr::new(p),
                    std::ffi::OsStr::new("-l"),
                    std::ffi::OsStr::new(p),
                ]);
            }
            args.extend([input.as_os_str(), "-".as_ref()]);
            if run_bounded(
                "pdftotext",
                &args,
                &output,
                None,
                30,
                (MAX_SUBPROCESS_OUTPUT + 1) as u64,
            )
            .await
            .is_ok()
            {
                if let Ok(out_bytes) = read_bounded_file(&output, MAX_SUBPROCESS_OUTPUT) {
                    let text = String::from_utf8_lossy(&out_bytes)
                        .replace('\0', "")
                        .trim()
                        .to_owned();
                    return Ok((text, page_count));
                }
            }
        }
    }

    let owned = bytes.to_vec();
    let extracted = tokio::task::spawn_blocking(move || documents::extract_pdf_pure(&owned))
        .await
        .map_err(|_| INVALID)??;
    Ok((extracted.text, extracted.page_count.or(page_count)))
}

/// Renders one 1-based page of a PDF to PNG bytes using `pdftoppm`, Ghostscript (`-dSAFER`),
/// or macOS `sips` (page 1 fallback).
pub async fn render_pdf_page_png(
    bytes: &[u8],
    page: u32,
) -> std::result::Result<Vec<u8>, &'static str> {
    if bytes.len() > MAX_PDF_FILE {
        return Err(TOO_LARGE);
    }
    if !documents::is_pdf_bytes(bytes) {
        return Err(INVALID);
    }
    if page == 0 {
        return Err("Page number must be 1 or greater.");
    }
    let dir = tempfile::tempdir().map_err(|_| UNAVAILABLE)?;
    let input = dir.path().join("input.pdf");
    let log = dir.path().join("render.log");
    std::fs::File::create(&input)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|_| UNAVAILABLE)?;

    let page_s = page.to_string();
    let prefix = dir.path().join("page");
    let pdftoppm_out = dir.path().join("page.png");
    if run_bounded(
        "pdftoppm",
        &[
            "-png".as_ref(),
            "-r".as_ref(),
            "150".as_ref(),
            "-f".as_ref(),
            page_s.as_ref(),
            "-l".as_ref(),
            page_s.as_ref(),
            "-singlefile".as_ref(),
            input.as_os_str(),
            prefix.as_os_str(),
        ],
        &log,
        None,
        30,
        (MAX_IMAGE_FILE + 1) as u64,
    )
    .await
    .is_ok()
        && pdftoppm_out.is_file()
    {
        return read_bounded_file(&pdftoppm_out, MAX_IMAGE_FILE);
    }

    let gs_out = dir.path().join("gs.png");
    let gs_device_arg = format!("-sOutputFile={}", gs_out.display());
    let gs_first = format!("-dFirstPage={page}");
    let gs_last = format!("-dLastPage={page}");
    if run_bounded(
        "gs",
        &[
            "-q".as_ref(),
            "-dSAFER".as_ref(),
            "-dBATCH".as_ref(),
            "-dNOPAUSE".as_ref(),
            "-sDEVICE=png16m".as_ref(),
            "-r150".as_ref(),
            gs_first.as_ref(),
            gs_last.as_ref(),
            gs_device_arg.as_ref(),
            input.as_os_str(),
        ],
        &log,
        None,
        30,
        (MAX_IMAGE_FILE + 1) as u64,
    )
    .await
    .is_ok()
        && gs_out.is_file()
    {
        return read_bounded_file(&gs_out, MAX_IMAGE_FILE);
    }

    #[cfg(target_os = "macos")]
    if page == 1 {
        let sips_out = dir.path().join("sips.png");
        if run_bounded(
            "sips",
            &[
                "-s".as_ref(),
                "format".as_ref(),
                "png".as_ref(),
                input.as_os_str(),
                "--out".as_ref(),
                sips_out.as_os_str(),
            ],
            &log,
            None,
            30,
            (MAX_IMAGE_FILE + 1) as u64,
        )
        .await
        .is_ok()
            && sips_out.is_file()
        {
            return read_bounded_file(&sips_out, MAX_IMAGE_FILE);
        }
    }

    Err("PDF page rendering requires pdftoppm or Ghostscript (gs).")
}

/// Probes basic audio/video container metadata via `ffprobe` when installed.
pub async fn probe_media(bytes: &[u8], ext_hint: &str) -> Option<Value> {
    if bytes.len() > MAX_VIDEO_FILE {
        return None;
    }
    let safe_ext = ext_hint
        .trim_start_matches('.')
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect::<String>();
    let filename = if safe_ext.is_empty() {
        "input.bin".to_owned()
    } else {
        format!("input.{safe_ext}")
    };
    let dir = tempfile::tempdir().ok()?;
    let input = dir.path().join(filename);
    let output = dir.path().join("probe.json");
    std::fs::File::create(&input)
        .and_then(|mut f| f.write_all(bytes))
        .ok()?;
    run_bounded(
        "ffprobe",
        &[
            "-v".as_ref(),
            "error".as_ref(),
            "-protocol_whitelist".as_ref(),
            "file".as_ref(),
            "-format_whitelist".as_ref(),
            video::MEDIA_FORMATS.as_ref(),
            "-print_format".as_ref(),
            "json".as_ref(),
            "-show_format".as_ref(),
            "-show_streams".as_ref(),
            input.as_os_str(),
        ],
        &output,
        None,
        15,
        256 * 1024,
    )
    .await
    .ok()?;
    let raw = read_bounded_file(&output, 256 * 1024).ok()?;
    let parsed: Value = serde_json::from_slice(&raw).ok()?;
    let duration_seconds = parsed
        .pointer("/format/duration")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .map(|d| (d * 100.0).round() / 100.0);
    let streams = parsed.get("streams").and_then(Value::as_array)?;
    let video = streams.iter().find(|s| s["codec_type"] == "video");
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let mut meta = serde_json::Map::new();
    if let Some(duration) = duration_seconds {
        meta.insert("durationSeconds".into(), json!(duration));
    }
    if let Some(stream) = video {
        if let Some(codec) = stream["codec_name"].as_str() {
            meta.insert("videoCodec".into(), json!(codec));
        }
        if let Some(w) = stream["width"].as_u64() {
            meta.insert("width".into(), json!(w));
        }
        if let Some(h) = stream["height"].as_u64() {
            meta.insert("height".into(), json!(h));
        }
    }
    if let Some(stream) = audio {
        if let Some(codec) = stream["codec_name"].as_str() {
            meta.insert("audioCodec".into(), json!(codec));
        }
        if let Some(rate) = stream["sample_rate"].as_str() {
            meta.insert("sampleRate".into(), json!(rate));
        }
        if let Some(ch) = stream["channels"].as_u64() {
            meta.insert("channels".into(), json!(ch));
        }
    }
    (!meta.is_empty()).then_some(Value::Object(meta))
}

/// Detects an audio container's format name and MIME type from magic bytes first, then extension.
pub fn audio_format_and_mime(bytes: &[u8], format_hint: &str) -> (&'static str, &'static str) {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return ("wav", "audio/wav");
    }
    if bytes.starts_with(b"OggS") {
        return ("ogg", "audio/ogg");
    }
    if bytes.starts_with(b"fLaC") {
        return ("flac", "audio/flac");
    }
    if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
    {
        return ("mp3", "audio/mpeg");
    }
    if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        return ("m4a", "audio/mp4");
    }
    if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return ("webm", "audio/webm");
    }

    match format_hint
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "wav" => ("wav", "audio/wav"),
        "ogg" | "oga" | "opus" => ("ogg", "audio/ogg"),
        "flac" => ("flac", "audio/flac"),
        "m4a" | "mp4" | "aac" => ("m4a", "audio/mp4"),
        "webm" => ("webm", "audio/webm"),
        _ => ("mp3", "audio/mpeg"),
    }
}

fn ffmpeg_audio_demuxer(format: &str) -> Option<&'static str> {
    match format {
        "ogg" | "oga" | "opus" => Some("ogg"),
        "mp3" => Some("mp3"),
        "m4a" | "mp4" => Some("mov"),
        "wav" => Some("wav"),
        "flac" => Some("flac"),
        "webm" => Some("matroska"),
        _ => None,
    }
}

/// Decodes audio bytes via `ffmpeg` into mono 24 kHz signed 16-bit little-endian PCM (up to 180 s).
pub async fn decode_audio_pcm16_24k(
    bytes: &[u8],
    format_hint: &str,
) -> std::result::Result<Vec<u8>, &'static str> {
    const MAX_PCM_BYTES: usize = 24_000 * 2 * 180;

    if bytes.len() > MAX_AUDIO_FILE {
        return Err(TOO_LARGE);
    }
    let dir = tempfile::tempdir().map_err(|_| UNAVAILABLE)?;
    let input = dir.path().join("input.audio");
    let output = dir.path().join("audio.pcm");
    std::fs::File::create(&input)
        .and_then(|mut f| f.write_all(bytes))
        .map_err(|_| UNAVAILABLE)?;

    let (detected_fmt, _) = audio_format_and_mime(bytes, format_hint);
    let mut args: Vec<&std::ffi::OsStr> = vec![
        "-nostdin".as_ref(),
        "-v".as_ref(),
        "error".as_ref(),
        "-protocol_whitelist".as_ref(),
        "pipe".as_ref(),
    ];
    if let Some(fmt) = ffmpeg_audio_demuxer(detected_fmt) {
        args.extend([std::ffi::OsStr::new("-f"), std::ffi::OsStr::new(fmt)]);
    }
    args.extend([
        std::ffi::OsStr::new("-i"),
        std::ffi::OsStr::new("pipe:0"),
        std::ffi::OsStr::new("-t"),
        std::ffi::OsStr::new("180"),
        std::ffi::OsStr::new("-ac"),
        std::ffi::OsStr::new("1"),
        std::ffi::OsStr::new("-ar"),
        std::ffi::OsStr::new("24000"),
        std::ffi::OsStr::new("-f"),
        std::ffi::OsStr::new("s16le"),
        std::ffi::OsStr::new("pipe:1"),
    ]);
    run_bounded(
        "ffmpeg",
        &args,
        &output,
        Some(&input),
        30,
        (MAX_PCM_BYTES + 1) as u64,
    )
    .await
    .map_err(|err| {
        if err == TOO_LARGE {
            TOO_LARGE
        } else {
            "Audio decoding requires ffmpeg."
        }
    })?;
    let pcm = read_bounded_file(&output, MAX_PCM_BYTES)?;
    if pcm.is_empty() {
        return Err("Audio file contains no decodable sound.");
    }
    Ok(pcm)
}

/// Prepares audio bytes for OpenAI-compatible `input_audio` payloads.
/// Passes `wav` and `mp3` through unchanged; transcodes other formats to MP3 via `ffmpeg` when
/// available, falling back to the original bytes if `ffmpeg` is unavailable or fails.
pub async fn prepare_input_audio(
    bytes: Vec<u8>,
    format_hint: &str,
) -> std::result::Result<(&'static str, &'static str, Vec<u8>), &'static str> {
    if bytes.len() > MAX_AUDIO_FILE {
        return Err(TOO_LARGE);
    }
    let (fmt, mime) = audio_format_and_mime(&bytes, format_hint);
    if matches!(fmt, "wav" | "mp3") {
        return Ok((fmt, mime, bytes));
    }

    if let Ok(dir) = tempfile::tempdir() {
        let input = dir.path().join("input.audio");
        let output = dir.path().join("audio.mp3");
        if std::fs::File::create(&input)
            .and_then(|mut f| f.write_all(&bytes))
            .is_ok()
        {
            let mut args: Vec<&std::ffi::OsStr> = vec![
                "-nostdin".as_ref(),
                "-v".as_ref(),
                "error".as_ref(),
                "-protocol_whitelist".as_ref(),
                "pipe".as_ref(),
            ];
            if let Some(forced) = ffmpeg_audio_demuxer(fmt) {
                args.extend([std::ffi::OsStr::new("-f"), std::ffi::OsStr::new(forced)]);
            }
            args.extend([
                std::ffi::OsStr::new("-i"),
                std::ffi::OsStr::new("pipe:0"),
                std::ffi::OsStr::new("-t"),
                std::ffi::OsStr::new("300"),
                std::ffi::OsStr::new("-ac"),
                std::ffi::OsStr::new("1"),
                std::ffi::OsStr::new("-ar"),
                std::ffi::OsStr::new("24000"),
                std::ffi::OsStr::new("-b:a"),
                std::ffi::OsStr::new("64k"),
                std::ffi::OsStr::new("-f"),
                std::ffi::OsStr::new("mp3"),
                std::ffi::OsStr::new("pipe:1"),
            ]);
            if run_bounded(
                "ffmpeg",
                &args,
                &output,
                Some(&input),
                30,
                (MAX_AUDIO_FILE + 1) as u64,
            )
            .await
            .is_ok()
            {
                if let Ok(mp3) = read_bounded_file(&output, MAX_AUDIO_FILE) {
                    if !mp3.is_empty() {
                        return Ok(("mp3", "audio/mpeg", mp3));
                    }
                }
            }
        }
    }

    Ok((fmt, mime, bytes))
}

/// Helper to extract Office document text on a blocking worker thread.
pub async fn extract_office_text(
    kind: MediaKind,
    bytes: Vec<u8>,
    max_output_bytes: usize,
) -> std::result::Result<String, &'static str> {
    let doc_kind = match kind {
        MediaKind::Docx => DocumentKind::Docx,
        MediaKind::Xlsx => DocumentKind::Xlsx,
        MediaKind::Pptx => DocumentKind::Pptx,
        _ => return Err(INVALID),
    };
    tokio::task::spawn_blocking(move || {
        documents::extract_office(doc_kind, &bytes, max_output_bytes)
    })
    .await
    .map_err(|_| INVALID)?
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One second of red followed by one second of blue. External media tools are optional.
    pub(crate) fn video_sample() -> Option<Vec<u8>> {
        use std::process::Command;
        for tool in ["ffmpeg", "ffprobe"] {
            if Command::new(tool).arg("-version").output().is_err() {
                return None;
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=320x180:r=10:d=1",
            ])
            .args(["-f", "lavfi", "-i", "color=c=blue:s=320x180:r=10:d=1"])
            .args([
                "-filter_complex",
                "[0:v][1:v]concat=n=2[v]",
                "-map",
                "[v]",
                "-c:v",
                "mpeg4",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        Some(std::fs::read(path).unwrap())
    }

    #[test]
    fn video_sheet_validates_count_times_and_single_frame_exclusion() {
        assert!(FrameSheet::requested(None, None).unwrap().is_none());
        assert!(FrameSheet::requested(Some(0.0), Some(&[1.0])).is_err());
        for times in [&[][..], &[-0.1], &[f64::NAN], &[f64::INFINITY], &[0.0; 13]] {
            assert!(FrameSheet::requested(None, Some(times)).is_err());
        }
        for count in 1..=12 {
            let times = vec![0.0; count];
            let sheet = FrameSheet::requested(None, Some(&times)).unwrap().unwrap();
            assert_eq!(sheet.times.len(), count);
            assert!(sheet.columns * sheet.columns >= count as u32);
        }
    }

    #[test]
    fn classifies_media_by_magic_mime_and_extension() {
        assert_eq!(
            classify_bytes_and_name(b"%PDF-1.7\n", None, Some("doc.bin")),
            MediaKind::Pdf
        );
        assert_eq!(
            classify_bytes_and_name(b"GIF89a\x01\x00\x01\x00", None, None),
            MediaKind::Image
        );
        assert_eq!(
            classify_bytes_and_name(b"", Some("video/mp4"), Some("clip.bin")),
            MediaKind::Video
        );
        assert_eq!(
            classify_bytes_and_name(b"", None, Some("voice.ogg")),
            MediaKind::Audio
        );
        assert_eq!(
            classify_bytes_and_name(b"", None, Some("deck.pptx")),
            MediaKind::Pptx
        );
        assert_eq!(
            classify_bytes_and_name(b"hello world", None, Some("note.txt")),
            MediaKind::Text
        );
        assert_eq!(
            classify_bytes_and_name(&[0, 1, 2, 255], None, Some("data.bin")),
            MediaKind::Binary
        );
    }

    #[test]
    fn prepares_gif_and_rejects_non_images() {
        let mut gif_bytes = Vec::new();
        {
            let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                2,
                2,
                image::Rgb([10, 200, 30]),
            ));
            img.write_to(&mut Cursor::new(&mut gif_bytes), ImageFormat::Gif)
                .unwrap();
        }
        let prepared = prepare_tool_image(gif_bytes).unwrap();
        assert_eq!(prepared.width, 2);
        assert_eq!(prepared.height, 2);
        assert_eq!(prepared.mime_type, "image/png");
        assert!(prepare_tool_image(b"not an image".to_vec()).is_err());
    }

    #[test]
    fn detects_audio_format_and_mime_from_magic_and_extension() {
        assert_eq!(
            audio_format_and_mime(b"RIFF\x00\x00\x00\x00WAVEfmt ", "bin"),
            ("wav", "audio/wav")
        );
        assert_eq!(
            audio_format_and_mime(b"OggS\x00\x02", "bin"),
            ("ogg", "audio/ogg")
        );
        assert_eq!(
            audio_format_and_mime(b"fLaC\x00\x00", "bin"),
            ("flac", "audio/flac")
        );
        assert_eq!(
            audio_format_and_mime(b"ID3\x04\x00", "bin"),
            ("mp3", "audio/mpeg")
        );
        assert_eq!(
            audio_format_and_mime(b"\x00\x00\x00\x18ftypM4A ", "bin"),
            ("m4a", "audio/mp4")
        );
        assert_eq!(
            audio_format_and_mime(b"unknown", "opus"),
            ("ogg", "audio/ogg")
        );
        assert_eq!(
            audio_format_and_mime(b"unknown", "wav"),
            ("wav", "audio/wav")
        );
    }

    #[tokio::test]
    async fn prepare_input_audio_passes_wav_through_unchanged() {
        let wav = b"RIFF\x00\x00\x00\x00WAVEfmt ".to_vec();
        let (fmt, mime, out) = prepare_input_audio(wav.clone(), "ogg").await.unwrap();
        assert_eq!(fmt, "wav");
        assert_eq!(mime, "audio/wav");
        assert_eq!(out, wav);
    }
}
