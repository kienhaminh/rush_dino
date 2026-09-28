//! Uploads: files of other formats the operator adds to a Project's Library.
//! The desktop app extracts their text; the managed folder keeps the original
//! as `uploads/<name>` and the text beside it as `uploads/<name>.txt`, which
//! is what the index reads.
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;

use rushdino_common::{AppError, Result};

pub const MAX_ORIGINAL_BYTES: u64 = 25 * 1024 * 1024;
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Upload {
    pub name: String,
    pub path: String,
    pub text_path: String,
    pub bytes: u64,
    pub text_bytes: u64,
    pub uploaded_at: String,
}

pub fn dir(home: &Path, project: &str) -> PathBuf {
    super::managed_dir(home, project).join("uploads")
}

/// `path` lies in some Project's `uploads/` folder, where agents never write.
pub fn contains(home: &Path, path: &Path) -> bool {
    let path = super::canonical(path);
    let Ok(relative) = path.strip_prefix(super::canonical(&home.join("projects"))) else {
        return false;
    };
    let parts: Vec<_> = relative.components().collect();
    parts.len() >= 4 && parts[1].as_os_str() == "library" && parts[2].as_os_str() == "uploads"
}

/// `path` is the extracted text of an upload: `<name>.txt` beside `<name>`.
pub(super) fn is_text(path: &Path) -> bool {
    path.to_str()
        .and_then(|p| p.strip_suffix(".txt"))
        .is_some_and(|original| Path::new(original).is_file())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.len() <= 255
        && !name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
}

/// Copies `source` into the Project's uploads with its extracted `text`.
pub async fn store(home: &Path, project: &str, source: &Path, text: &str) -> Result<Upload> {
    if !source.is_absolute() {
        return Err(AppError::Validation(format!(
            "{} is not an absolute path",
            source.display()
        )));
    }
    let meta = tokio::fs::metadata(source)
        .await
        .map_err(|e| AppError::Validation(format!("{} is not readable: {e}", source.display())))?;
    if !meta.is_file() {
        return Err(AppError::Validation(format!(
            "{} is not a file",
            source.display()
        )));
    }
    if meta.len() > MAX_ORIGINAL_BYTES {
        return Err(AppError::Validation(format!(
            "{} is {} bytes, over the {MAX_ORIGINAL_BYTES} byte upload limit",
            source.display(),
            meta.len()
        )));
    }
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| valid_name(n))
        .ok_or_else(|| {
            AppError::Validation(format!("{} has no usable file name", source.display()))
        })?
        .to_owned();
    if text.trim().is_empty() {
        return Err(AppError::Validation(format!(
            "{name} has no text; scanned documents need OCR, which uploads do not do"
        )));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(AppError::Validation(format!(
            "the text of {name} is {} bytes, over the {MAX_TEXT_BYTES} byte limit",
            text.len()
        )));
    }
    let dir = dir(home, project);
    tokio::fs::create_dir_all(&dir).await?;
    let original = dir.join(&name);
    let text_path = dir.join(format!("{name}.txt"));
    if original.exists() || text_path.exists() {
        return Err(AppError::Conflict(format!(
            "an upload named {name} already exists in this Project"
        )));
    }
    tokio::fs::copy(source, &original).await?;
    if let Err(err) = tokio::fs::write(&text_path, text).await {
        let _ = tokio::fs::remove_file(&original).await;
        return Err(err.into());
    }
    upload(&original).await
}

async fn upload(original: &Path) -> Result<Upload> {
    let text_path = PathBuf::from(format!("{}.txt", original.display()));
    let meta = tokio::fs::metadata(original).await?;
    let text = tokio::fs::metadata(&text_path).await?;
    let uploaded: DateTime<Utc> = text
        .modified()
        .map(Into::into)
        .unwrap_or_else(|_| Utc::now());
    Ok(Upload {
        name: original
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: original.display().to_string(),
        text_path: text_path.display().to_string(),
        bytes: meta.len(),
        text_bytes: text.len(),
        uploaded_at: uploaded.to_rfc3339(),
    })
}

/// The Project's uploads, newest first.
pub async fn list(home: &Path, project: &str) -> Result<Vec<Upload>> {
    let mut entries = match tokio::fs::read_dir(dir(home, project)).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if !entry.file_type().await?.is_file() || is_text(&path) {
            continue;
        }
        if Path::new(&format!("{}.txt", path.display())).is_file() {
            out.push(upload(&path).await?);
        }
    }
    out.sort_by(|a, b| b.uploaded_at.cmp(&a.uploaded_at));
    Ok(out)
}
