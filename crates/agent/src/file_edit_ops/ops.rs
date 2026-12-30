use std::path::Path;

use tokio::fs;

use rushdino_client_rpc::file_page;
use rushdino_common::{AppError, Result};

const BINARY_PROBE_BYTES: usize = 8192;

fn decode(bytes: &[u8]) -> std::result::Result<&str, String> {
    if bytes[..bytes.len().min(BINARY_PROBE_BYTES)].contains(&0) {
        return Err(format!("is a binary file ({} bytes)", bytes.len()));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("is not UTF-8 text ({} bytes)", bytes.len()))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

fn refusal(path: &Path, reason: &str, advice: &str) -> AppError {
    AppError::Validation(format!("{} {reason}; {advice}", path.display()))
}

/// Reads a page of a file with line numbers (`offset` 0-based, `limit` lines).
pub async fn read_file(path: &Path, offset: usize, limit: usize) -> Result<String> {
    let bytes = fs::read(path).await?;
    let name = path.file_name().and_then(|s| s.to_str()).map(str::to_owned);
    if let Some(kind) = crate::media::documents::detect_document(&bytes, name.as_deref()) {
        let doc_bytes = bytes;
        let (text, page_count) = tokio::task::spawn_blocking(move || match kind {
            crate::media::documents::DocumentKind::Pdf => {
                crate::media::documents::extract_pdf_pure(&doc_bytes)
                    .map(|document| (document.text, document.page_count))
            }
            other => crate::media::documents::extract_office(
                other,
                &doc_bytes,
                crate::media::documents::MAX_EXTRACTED_TEXT_BYTES,
            )
            .map(|text| (text, None)),
        })
        .await
        .map_err(|err| AppError::Agent(format!("document worker failed: {err}")))?
        .map_err(|err| refusal(path, err, "use bash or view_image to inspect it"))?;
        if text.trim().is_empty() && kind == crate::media::documents::DocumentKind::Pdf {
            let display_name = name.as_deref().unwrap_or("document.pdf");
            let pages = page_count
                .map(|n| format!(" ({n} pages)"))
                .unwrap_or_default();
            return Ok(format!(
                "[PDF file: {display_name}{pages} contains no selectable text (likely scanned). Use view_image with path and page=1 to inspect it visually.]"
            ));
        }
        let page = file_page(&text, offset, limit);
        if offset == 0 {
            let meta = match (kind, page_count) {
                (crate::media::documents::DocumentKind::Pdf, Some(n)) => {
                    format!("[Extracted from PDF ({n} pages)]\n")
                }
                _ => format!("[Extracted from {}]\n", kind.label()),
            };
            return Ok(format!("{meta}{page}"));
        }
        return Ok(page);
    }
    let text = match decode(&bytes) {
        Ok(text) => text,
        Err(reason) => {
            if is_visual_media(&bytes, name.as_deref()) {
                return Err(refusal(
                    path,
                    &reason,
                    "this is a visual media file; inspect it with view_image",
                ));
            }
            return Err(refusal(
                path,
                &reason,
                "read opens text only; inspect it with bash (`file`, `xxd | head`)",
            ));
        }
    };
    Ok(file_page(text, offset, limit))
}

fn is_visual_media(bytes: &[u8], name: Option<&str>) -> bool {
    let image_magic = bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP");
    if image_magic {
        return true;
    }
    name.and_then(|n| n.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .is_some_and(|ext| matches!(ext.as_str(), "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v"))
}
