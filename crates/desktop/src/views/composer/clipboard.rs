//! Smart paste handling for the composer: Finder files, clipboard images (including macOS
//! browser/app "Copy Image" where a URL or label sits beside image bytes), and oversized text
//! blocks folded into `.txt` attachments.

use std::io::Cursor;
use std::path::PathBuf;

use gpui::{ClipboardEntry, ClipboardItem};

use super::is_image_attachment_path;

pub(super) const LONG_PASTE_CHAR_LIMIT: usize = 6_000;
pub(super) const LONG_PASTE_LINE_LIMIT: usize = 120;
pub(super) const MAX_CLIPBOARD_IMAGE_BYTES: usize = 25 * 1024 * 1024;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PastePayload {
    Files(Vec<PathBuf>),
    Image {
        filename: String,
        png_bytes: Vec<u8>,
    },
    LongText {
        filename: String,
        bytes: Vec<u8>,
    },
}

pub(super) fn extract_paste_payload(clipboard: &ClipboardItem) -> Option<PastePayload> {
    // 1. Copied local files/folders take priority over any accompanying filename text.
    for entry in clipboard.entries() {
        if let ClipboardEntry::ExternalPaths(paths) = entry
            && !paths.paths().is_empty()
        {
            return Some(PastePayload::Files(paths.paths().to_vec()));
        }
    }

    // 2. On macOS, inspect NSPasteboard directly because gpui-pre-macos returns early when
    // `public.utf8-plain-text` is present, losing images from browser/Figma/Slack "Copy Image".
    #[cfg(target_os = "macos")]
    if let Some(payload) = mac::extract_image_from_pasteboard() {
        return Some(payload);
    }

    // 3. Fallback to GPUI's ClipboardEntry::Image (non-macOS and TestAppContext tests).
    for entry in clipboard.entries() {
        if let ClipboardEntry::Image(image) = entry
            && !image.bytes.is_empty()
            && image.bytes.len() <= MAX_CLIPBOARD_IMAGE_BYTES
            && let Some(png_bytes) = normalize_image_to_png(&image.bytes)
        {
            return Some(PastePayload::Image {
                filename: pasted_image_filename(),
                png_bytes,
            });
        }
    }

    // 4. Fold very long text/log pastes into an attached `.txt` file.
    if let Some(text) = clipboard.text()
        && is_long_text_paste(&text)
    {
        return Some(PastePayload::LongText {
            filename: pasted_text_filename(),
            bytes: text.into_bytes(),
        });
    }

    None
}

pub(super) fn is_long_text_paste(text: &str) -> bool {
    text.chars().count() > LONG_PASTE_CHAR_LIMIT || text.lines().count() > LONG_PASTE_LINE_LIMIT
}

pub(super) fn should_prefer_clipboard_image(
    has_explicit_raster: bool,
    has_tiff: bool,
    plain_text: Option<&str>,
) -> bool {
    if !has_explicit_raster && !has_tiff {
        return false;
    }
    let Some(text) = plain_text else {
        return true;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    // Tabular spreadsheet copies and multi-line text/code should always paste as text.
    if text.contains('\t') || text.contains('\n') || text.contains('\r') {
        return false;
    }
    let is_url = trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("file://");
    if has_explicit_raster {
        return is_url || trimmed.chars().count() <= 240;
    }
    // Only TIFF is present alongside single-line text: prefer image only when the text is a
    // URL or image filename (e.g. Preview/Safari), not a rich-text word copied from a document.
    is_url || is_image_attachment_path(trimmed)
}

pub(super) fn normalize_image_to_png(raw_bytes: &[u8]) -> Option<Vec<u8>> {
    if raw_bytes.is_empty() || raw_bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
        return None;
    }
    if raw_bytes.starts_with(PNG_MAGIC)
        && image::load_from_memory_with_format(raw_bytes, image::ImageFormat::Png).is_ok()
    {
        return Some(raw_bytes.to_vec());
    }
    let decoded = image::load_from_memory(raw_bytes).ok()?;
    let mut out = Vec::new();
    decoded
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    if out.is_empty() || out.len() > MAX_CLIPBOARD_IMAGE_BYTES {
        return None;
    }
    Some(out)
}

fn pasted_image_filename() -> String {
    format!(
        "pasted-image-{}.png",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    )
}

fn pasted_text_filename() -> String {
    format!(
        "pasted-text-{}.txt",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    )
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2_app_kit::NSPasteboard;
    use objc2_foundation::NSString;

    use super::{
        MAX_CLIPBOARD_IMAGE_BYTES, PastePayload, normalize_image_to_png, pasted_image_filename,
        should_prefer_clipboard_image,
    };

    const EXPLICIT_RASTER_TYPES: &[&str] = &[
        "public.png",
        "public.jpeg",
        "public.webp",
        "com.compuserve.gif",
    ];
    const TIFF_TYPE: &str = "public.tiff";
    const PLAIN_TEXT_TYPE: &str = "public.utf8-plain-text";

    pub(super) fn extract_image_from_pasteboard() -> Option<PastePayload> {
        let pasteboard = NSPasteboard::generalPasteboard();
        let types = pasteboard.types()?;

        let has_type = |name: &str| {
            let uti = NSString::from_str(name);
            types.containsObject(&uti)
        };

        let explicit_type = EXPLICIT_RASTER_TYPES
            .iter()
            .copied()
            .find(|uti| has_type(uti));
        let has_tiff = has_type(TIFF_TYPE);
        if explicit_type.is_none() && !has_tiff {
            return None;
        }

        let plain_text = if has_type(PLAIN_TEXT_TYPE) {
            let uti = NSString::from_str(PLAIN_TEXT_TYPE);
            pasteboard.stringForType(&uti).map(|s| s.to_string())
        } else {
            None
        };

        if !should_prefer_clipboard_image(explicit_type.is_some(), has_tiff, plain_text.as_deref())
        {
            return None;
        }

        let candidates = explicit_type
            .into_iter()
            .chain(has_tiff.then_some(TIFF_TYPE));
        for uti_name in candidates {
            let uti = NSString::from_str(uti_name);
            let Some(data) = pasteboard.dataForType(&uti) else {
                continue;
            };
            let bytes = data.to_vec();
            if bytes.is_empty() || bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
                continue;
            }
            if let Some(png_bytes) = normalize_image_to_png(&bytes) {
                return Some(PastePayload::Image {
                    filename: pasted_image_filename(),
                    png_bytes,
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ExternalPaths, Image, ImageFormat};
    use image::{ImageFormat as ImgFmt, Rgba, RgbaImage};

    fn sample_image_bytes(format: ImgFmt) -> Vec<u8> {
        let mut buf = Vec::new();
        if format == ImgFmt::Jpeg {
            let mut img = image::RgbImage::new(2, 2);
            img.put_pixel(0, 0, image::Rgb([255, 0, 0]));
            img.put_pixel(1, 1, image::Rgb([0, 0, 255]));
            img.write_to(&mut Cursor::new(&mut buf), format).unwrap();
        } else {
            let mut img = RgbaImage::new(2, 2);
            img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
            img.put_pixel(1, 1, Rgba([0, 0, 255, 255]));
            img.write_to(&mut Cursor::new(&mut buf), format).unwrap();
        }
        buf
    }

    #[test]
    fn image_preference_distinguishes_copy_image_from_text_and_tables() {
        assert!(!should_prefer_clipboard_image(false, false, None));
        assert!(should_prefer_clipboard_image(true, false, None));
        assert!(should_prefer_clipboard_image(false, true, Some("   ")));
        assert!(should_prefer_clipboard_image(
            true,
            false,
            Some("https://example.com/photo.png")
        ));
        assert!(should_prefer_clipboard_image(
            true,
            false,
            Some("screenshot.png")
        ));
        assert!(should_prefer_clipboard_image(
            false,
            true,
            Some("https://example.com/banner")
        ));
        assert!(should_prefer_clipboard_image(
            false,
            true,
            Some("diagram.JPG")
        ));
        // Multi-line text or tabular spreadsheet data must stay text.
        assert!(!should_prefer_clipboard_image(
            true,
            true,
            Some("a\tb\n1\t2")
        ));
        assert!(!should_prefer_clipboard_image(
            true,
            false,
            Some("line 1\nline 2")
        ));
        // Single-line plain word with only TIFF fallback (e.g. styled text) stays text.
        assert!(!should_prefer_clipboard_image(
            false,
            true,
            Some("Hello world")
        ));
    }

    #[test]
    fn normalize_image_passes_png_and_converts_tiff_and_jpeg() {
        let png = sample_image_bytes(ImgFmt::Png);
        assert_eq!(normalize_image_to_png(&png).unwrap(), png);

        let jpeg = sample_image_bytes(ImgFmt::Jpeg);
        let from_jpeg = normalize_image_to_png(&jpeg).unwrap();
        assert!(from_jpeg.starts_with(PNG_MAGIC));

        let tiff = sample_image_bytes(ImgFmt::Tiff);
        let from_tiff = normalize_image_to_png(&tiff).unwrap();
        assert!(from_tiff.starts_with(PNG_MAGIC));

        assert!(normalize_image_to_png(b"not an image").is_none());
        assert!(normalize_image_to_png(b"").is_none());
    }

    #[test]
    fn long_text_paste_triggers_above_char_or_line_limit() {
        assert!(!is_long_text_paste("short text"));
        assert!(!is_long_text_paste(&"a".repeat(LONG_PASTE_CHAR_LIMIT)));
        assert!(is_long_text_paste(&"a".repeat(LONG_PASTE_CHAR_LIMIT + 1)));
        let lines_ok = vec!["x"; LONG_PASTE_LINE_LIMIT].join("\n");
        let lines_over = vec!["x"; LONG_PASTE_LINE_LIMIT + 1].join("\n");
        assert!(!is_long_text_paste(&lines_ok));
        assert!(is_long_text_paste(&lines_over));
    }

    #[test]
    fn extract_payload_handles_files_images_and_long_or_short_text() {
        let files = ClipboardItem {
            entries: vec![
                ClipboardEntry::ExternalPaths(ExternalPaths(
                    [PathBuf::from("/tmp/report.pdf")].into_iter().collect(),
                )),
                ClipboardEntry::String(gpui::ClipboardString::new("/tmp/report.pdf".to_owned())),
            ],
        };
        assert_eq!(
            extract_paste_payload(&files),
            Some(PastePayload::Files(vec![PathBuf::from("/tmp/report.pdf")]))
        );

        let short = ClipboardItem::new_string("hello".to_owned());
        // On macOS dev machines the system pasteboard might hold an image during tests;
        // check non-image cases with explicit helpers above when macOS pasteboard is populated.
        if cfg!(not(target_os = "macos")) {
            assert_eq!(extract_paste_payload(&short), None);

            let png = sample_image_bytes(ImgFmt::Png);
            let img_item =
                ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png.clone()));
            match extract_paste_payload(&img_item) {
                Some(PastePayload::Image {
                    filename,
                    png_bytes,
                }) => {
                    assert!(filename.ends_with(".png"));
                    assert_eq!(png_bytes, png);
                }
                other => panic!("expected Image payload, got {other:?}"),
            }

            let long = "z".repeat(LONG_PASTE_CHAR_LIMIT + 10);
            let long_item = ClipboardItem::new_string(long.clone());
            match extract_paste_payload(&long_item) {
                Some(PastePayload::LongText { filename, bytes }) => {
                    assert!(filename.ends_with(".txt"));
                    assert_eq!(bytes, long.into_bytes());
                }
                other => panic!("expected LongText payload, got {other:?}"),
            }
        }
    }
}
