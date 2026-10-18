//! Uploads: files of other formats the operator adds to a Project's Library.
//! The desktop app extracts their text; the managed folder keeps the original
//! as `uploads/<name>` and the text beside it as `uploads/<name>.txt`, which
//! is what the index reads.
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use serde::Serialize;
use tokio::io::AsyncReadExt;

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
    let parts: Vec<_> = relative.components().map(|part| part.as_os_str()).collect();
    parts.len() >= 2 && super::names_folder(parts[1], "library") && below_managed(&parts[2..])
}

/// `parts`, below a managed folder, lie in its `uploads/` folder.
pub fn below_managed(parts: &[&OsStr]) -> bool {
    parts.len() >= 2 && super::names_folder(parts[0], "uploads")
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

/// Reads an upload's extracted text from its own managed uploads directory.
pub async fn read_text(home: &Path, project: &str, name: &str) -> Result<String> {
    if project.is_empty()
        || project == "."
        || project == ".."
        || project
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
    {
        return Err(AppError::Validation("invalid Project id".into()));
    }
    if !valid_name(name) {
        return Err(AppError::Validation("invalid upload name".into()));
    }

    let projects = canonicalize_or_not_found(&home.join("projects")).await?;
    let library = projects.join(project).join("library");
    let resolved_library = canonicalize_or_not_found(&library).await?;
    if resolved_library != library {
        return Err(AppError::Validation(
            "Project Library path is not managed by this Project".into(),
        ));
    }
    let uploads = library.join("uploads");
    let resolved_uploads = canonicalize_or_not_found(&uploads).await?;
    if resolved_uploads != uploads {
        return Err(AppError::Validation(
            "Project uploads path is not managed by this Project".into(),
        ));
    }

    let original = uploads.join(name);
    let text_path = uploads.join(format!("{name}.txt"));
    let original_meta = symlink_metadata_or_not_found(&original).await?;
    if !original_meta.file_type().is_file() {
        return Err(AppError::Validation(
            "upload original is not a regular file".into(),
        ));
    }
    let text_meta = symlink_metadata_or_not_found(&text_path).await?;
    if !text_meta.file_type().is_file() {
        return Err(AppError::Validation(
            "upload text is not a regular file".into(),
        ));
    }

    let resolved_original = canonicalize_or_not_found(&original).await?;
    let resolved_text = canonicalize_or_not_found(&text_path).await?;
    if resolved_original != original || resolved_text != text_path {
        return Err(AppError::Validation(
            "upload files must remain inside the Project uploads directory".into(),
        ));
    }
    if text_meta.len() > MAX_TEXT_BYTES as u64 {
        return Err(AppError::Validation(format!(
            "the text of {name} is over the {MAX_TEXT_BYTES} byte limit"
        )));
    }

    // Limit the read itself too, in case the file grows after its metadata was checked.
    let file = tokio::fs::File::open(&resolved_text).await?;
    let mut reader = file.take(MAX_TEXT_BYTES as u64 + 1);
    let mut text = String::new();
    reader.read_to_string(&mut text).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidData {
            AppError::Validation("upload text is not valid UTF-8".into())
        } else {
            AppError::Io(error)
        }
    })?;
    if text.len() > MAX_TEXT_BYTES {
        return Err(AppError::Validation(format!(
            "the text of {name} is over the {MAX_TEXT_BYTES} byte limit"
        )));
    }
    Ok(text)
}

async fn canonicalize_or_not_found(path: &Path) -> Result<PathBuf> {
    tokio::fs::canonicalize(path)
        .await
        .map_err(|error| map_missing_upload(error, "upload not found"))
}

async fn symlink_metadata_or_not_found(path: &Path) -> Result<std::fs::Metadata> {
    tokio::fs::symlink_metadata(path)
        .await
        .map_err(|error| map_missing_upload(error, "upload not found"))
}

fn map_missing_upload(error: std::io::Error, message: &str) -> AppError {
    if error.kind() == std::io::ErrorKind::NotFound {
        AppError::NotFound(message.into())
    } else {
        AppError::Io(error)
    }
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
