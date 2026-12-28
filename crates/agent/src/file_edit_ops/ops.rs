use std::{fmt::Write as _, path::Path};

use tokio::{fs, io::AsyncWriteExt};

use rushdino_common::{AppError, Result};

use crate::file_state::{FileStateStore, Purpose};

use super::{
    edits::{apply, prepare_write, unified_diff, Changed, Edit},
    guards::is_credentials_file,
    text::TextFile,
};

const WITHHELD: &str = "(diff withheld: the file holds credentials)\n";

fn refusal(path: &Path, reason: &str, advice: &str) -> AppError {
    AppError::Validation(format!("{} {reason}; {advice}", path.display()))
}

async fn modified(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path).await.ok()?.modified().ok()
}

/// Reads a page of a text file with line numbers (`offset` 0-based, `limit`
/// lines) and records the whole file's state for `session`'s later `edit` or
/// `write`.
pub async fn read_file(
    states: &FileStateStore,
    session: &str,
    path: &Path,
    offset: usize,
    limit: usize,
) -> Result<String> {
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
        let page = paginate(&text, offset, limit);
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
    let file = match TextFile::decode(&bytes) {
        Ok(file) => file,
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
    let canonical = fs::canonicalize(path).await?;
    states
        .record_async(session, &canonical, &bytes, modified(&canonical).await)
        .await;
    Ok(paginate(&file.text, offset, limit))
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

fn paginate(text: &str, offset: usize, limit: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return "[empty file]".to_owned();
    }
    if offset >= total {
        return format!("[file has {total} lines, offset {offset} is past the end]");
    }
    let end = offset.saturating_add(limit).min(total);
    let width = end.to_string().len();
    let mut out = String::new();
    for (index, line) in lines[offset..end].iter().enumerate() {
        let _ = writeln!(out, "{:>width$}\t{line}", offset + index + 1);
    }
    if end < total {
        let _ = write!(
            out,
            "\n[lines {}-{end} of {total} total; continue with offset {end}]",
            offset + 1
        );
    } else if offset > 0 {
        let _ = write!(out, "\n[lines {}-{end} of {total} total]", offset + 1);
    }
    out
}

/// Applies `edits` to the text file at `path` after checking `session` read its
/// current content; writes once, keeping line endings, BOM and permissions.
pub async fn edit_file(
    states: &FileStateStore,
    session: &str,
    path: &Path,
    label: &str,
    edits: &[Edit],
) -> Result<Changed> {
    let _write = states.lock_writes().await;
    let bytes = match fs::read(path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(refusal(path, "does not exist", "create it with write"));
        }
        Err(error) => return Err(error.into()),
    };
    let canonical = fs::canonicalize(path).await?;
    let file = TextFile::decode(&bytes)
        .map_err(|reason| refusal(path, &reason, "edit changes text files only"))?;
    let secret = is_credentials_file(&canonical);
    if !secret {
        states
            .check_async(session, &canonical, &bytes, Purpose::Edit)
            .await
            .map_err(AppError::Conflict)?;
    }
    let edits: Vec<Edit> = edits
        .iter()
        .map(|edit| Edit {
            old_text: file.normalize(&edit.old_text),
            new_text: file.normalize(&edit.new_text),
            replace_all: edit.replace_all,
        })
        .collect();
    let applied = apply(&file.text, &edits, !secret).map_err(AppError::Validation)?;
    let out = file.encode(&applied.text);
    fs::write(&canonical, &out).await?;
    states
        .record_async(session, &canonical, &out, modified(&canonical).await)
        .await;
    Ok(Changed {
        diff: if secret {
            WITHHELD.to_owned()
        } else {
            unified_diff(label, &file.text, &applied.text)
        },
        path: canonical,
        created: false,
        replacements: applied.replacements,
    })
}

/// Creates or overwrites the file at `path`. Overwriting needs `session` to have
/// read the current content and keeps its line ending, BOM, final newline and
/// permissions; a binary file is never overwritten.
pub async fn write_file(
    states: &FileStateStore,
    session: &str,
    path: &Path,
    label: &str,
    content: &str,
) -> Result<Changed> {
    let _write = states.lock_writes().await;
    let existing = match fs::read(path).await {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let Some(bytes) = existing else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).await?;
        }
        // Another process may have created the destination since the read.
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .await?;
        file.write_all(content.as_bytes()).await?;
        file.flush().await?;
        let canonical = fs::canonicalize(path).await?;
        states
            .record_async(
                session,
                &canonical,
                content.as_bytes(),
                modified(&canonical).await,
            )
            .await;
        return Ok(Changed {
            path: canonical,
            created: true,
            replacements: 0,
            diff: String::new(),
        });
    };
    let canonical = fs::canonicalize(path).await?;
    let file = TextFile::decode(&bytes).map_err(|reason| {
        refusal(
            path,
            &reason,
            "write replaces text files only; remove it with bash first if you mean to replace it",
        )
    })?;
    let secret = is_credentials_file(&canonical);
    if !secret {
        states
            .check_async(session, &canonical, &bytes, Purpose::Overwrite)
            .await
            .map_err(AppError::Conflict)?;
    }
    let out = prepare_write(Some(&file), content);
    fs::write(&canonical, &out).await?;
    states
        .record_async(session, &canonical, &out, modified(&canonical).await)
        .await;
    let new_text = TextFile::decode(&out).map(|f| f.text).unwrap_or_default();
    Ok(Changed {
        diff: if secret {
            WITHHELD.to_owned()
        } else {
            unified_diff(label, &file.text, &new_text)
        },
        path: canonical,
        created: false,
        replacements: 0,
    })
}
