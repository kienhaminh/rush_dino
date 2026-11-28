//! Domain logic for the Design Space (`builtin:design`): design files as folders of SVG and
//! HTML frames, listing pages, and safe frame text reading (docs/features/space-design.md).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

/// Frames directly in the design file's folder form this first page.
pub const ROOT_PAGE: &str = "Frames";
/// A frame larger than this is listed but its text is never served.
pub const MAX_FRAME_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignFile {
    pub id: String,
    pub name: String,
    pub path: String,
    pub conversation_id: String,
    pub mission_id: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameKind {
    Svg,
    Html,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignFrame {
    /// Relative to the design file's folder, `/`-separated: `<file>` or `<page>/<file>`.
    pub path: String,
    pub page: String,
    pub name: String,
    pub kind: FrameKind,
    pub bytes: u64,
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignPage {
    /// The page's subfolder, relative to the design file's folder; empty for [`ROOT_PAGE`]. Unique.
    pub folder: String,
    pub name: String,
    pub frames: Vec<DesignFrame>,
}

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn is_visible_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.')
}

fn frame_kind(file_name: &str) -> Option<(FrameKind, &str)> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    match ext.to_ascii_lowercase().as_str() {
        "svg" => Some((FrameKind::Svg, stem)),
        "html" => Some((FrameKind::Html, stem)),
        _ => None,
    }
}

/// The plain (not symlinked, not hidden) entries of `dir`, in name order.
fn plain_entries(dir: &Path) -> Vec<(String, fs::Metadata)> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(String, fs::Metadata)> = read
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !is_visible_name(&name) {
                return None;
            }
            let meta = fs::symlink_metadata(entry.path()).ok()?;
            (!meta.file_type().is_symlink()).then_some((name, meta))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

fn frames_in(dir: &Path, page: &str, prefix: Option<&str>) -> Vec<DesignFrame> {
    plain_entries(dir)
        .into_iter()
        .filter(|(_, meta)| meta.is_file())
        .filter_map(|(file_name, meta)| {
            let (kind, stem) = frame_kind(&file_name)?;
            let modified_at = meta.modified().ok().map(|time| {
                DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Nanos, true)
            });
            Some(DesignFrame {
                path: match prefix {
                    Some(prefix) => format!("{prefix}/{file_name}"),
                    None => file_name.clone(),
                },
                page: page.to_owned(),
                name: stem.to_owned(),
                kind,
                bytes: meta.len(),
                modified_at,
            })
        })
        .collect()
}

/// The pages of the design file at `folder`: its own frames first as [`ROOT_PAGE`], then every
/// direct subfolder that holds a frame, in name order. Hidden entries and symlinks are ignored.
pub fn list_pages(folder: &Path) -> Vec<DesignPage> {
    let mut pages = Vec::new();
    let root = frames_in(folder, ROOT_PAGE, None);
    if !root.is_empty() {
        pages.push(DesignPage {
            folder: String::new(),
            name: ROOT_PAGE.to_owned(),
            frames: root,
        });
    }
    for (name, meta) in plain_entries(folder) {
        if !meta.is_dir() {
            continue;
        }
        let frames = frames_in(&folder.join(&name), &name, Some(&name));
        if !frames.is_empty() {
            pages.push(DesignPage {
                folder: name.clone(),
                name,
                frames,
            });
        }
    }
    pages
}

/// The listed frame at `relative` inside `folder`; anything that is not a listed frame is refused.
pub fn find_frame(folder: &Path, relative: &str) -> Result<(DesignFrame, PathBuf)> {
    let frame = list_pages(folder)
        .into_iter()
        .flat_map(|page| page.frames)
        .find(|frame| frame.path == relative)
        .ok_or_else(|| AppError::NotFound(format!("no frame `{relative}` in this design file")))?;
    let full = relative
        .split('/')
        .fold(folder.to_path_buf(), |path, part| path.join(part));
    Ok((frame, full))
}

fn map_file(row: &sqlx::sqlite::SqliteRow) -> DesignFile {
    DesignFile {
        id: row.get("id"),
        name: row.get("name"),
        path: row.get("path"),
        conversation_id: row.get("conversation_id"),
        mission_id: row.get("mission_id"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

pub(crate) async fn load_file(pool: &sqlx::SqlitePool, id: &str) -> Result<DesignFile> {
    let row = sqlx::query(
        "SELECT id, name, path, conversation_id, mission_id, created_at, updated_at \
         FROM design_files WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown design file: {id}")))?;
    Ok(map_file(&row))
}

pub async fn list_files_rows(pool: &sqlx::SqlitePool) -> Result<Vec<DesignFile>> {
    let rows = sqlx::query(
        "SELECT id, name, path, conversation_id, mission_id, created_at, updated_at \
         FROM design_files ORDER BY updated_at DESC, id ASC",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(map_file).collect())
}

pub async fn get_file_detail(pool: &sqlx::SqlitePool, data_dir: &Path, id: &str) -> Result<Value> {
    let file = load_file(pool, id).await?;
    let (pages, error) = match crate::spaces::build::project_source::validate_folder(
        &file.path,
        data_dir,
        dirs::home_dir().as_deref(),
    ) {
        Ok(folder) => (list_pages(&folder), None),
        Err(err) => (Vec::new(), Some(err.to_string())),
    };
    Ok(json!({
        "file": file,
        "pages": pages,
        "folderError": error,
    }))
}

pub async fn get_frame_detail(
    pool: &sqlx::SqlitePool,
    data_dir: &Path,
    id: &str,
    frame_path: &str,
) -> Result<Value> {
    let file = load_file(pool, id).await?;
    let folder = crate::spaces::build::project_source::validate_folder(
        &file.path,
        data_dir,
        dirs::home_dir().as_deref(),
    )?;
    let (frame, full) = find_frame(&folder, frame_path.trim())?;
    if frame.bytes > MAX_FRAME_BYTES {
        return Err(AppError::Validation(format!(
            "frame `{}` is over 2 MB and is not drawn",
            frame.path
        )));
    }
    let content = read_frame_text(&folder, &full, &frame.path)?;
    Ok(json!({ "frame": frame, "content": content }))
}

#[cfg(unix)]
fn same_file(opened: &fs::Metadata, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.dev() == opened.dev() && meta.ino() == opened.ino())
}

#[cfg(not(unix))]
fn same_file(_opened: &fs::Metadata, _path: &Path) -> bool {
    true
}

/// Reads at most [`MAX_FRAME_BYTES`] of a regular file as UTF-8, so a frame swapped for a larger
/// file after it was listed is still refused.
fn read_frame_text(folder: &Path, full: &Path, relative: &str) -> Result<String> {
    use std::io::Read;
    let unreadable = |err: &dyn std::fmt::Display| {
        AppError::Validation(format!("frame `{relative}` is not readable text: {err}"))
    };
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // The last component is never followed; a frame swapped for a symlink fails to open.
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(full).map_err(|err| unreadable(&err))?;
    let opened = file.metadata().map_err(|err| unreadable(&err))?;
    if !opened.is_file() {
        return Err(unreadable(&"not a file"));
    }
    // A page folder swapped for a symlink after listing resolves outside the design file.
    let resolved = fs::canonicalize(full).map_err(|err| unreadable(&err))?;
    if !resolved.starts_with(folder) || !same_file(&opened, &resolved) {
        return Err(unreadable(&"it moved outside the design file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FRAME_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| unreadable(&err))?;
    if bytes.len() as u64 > MAX_FRAME_BYTES {
        return Err(AppError::Validation(format!(
            "frame `{relative}` is over 2 MB and is not drawn"
        )));
    }
    String::from_utf8(bytes).map_err(|err| unreadable(&err))
}

pub(crate) async fn register_file_row(
    pool: &Arc<sqlx::SqlitePool>,
    name: &str,
    given_name: Option<&str>,
    path: &str,
) -> Result<DesignFile> {
    let existing: Option<String> = sqlx::query_scalar("SELECT id FROM design_files WHERE path = ?1")
        .bind(path)
        .fetch_optional(pool.as_ref())
        .await?;
    if let Some(id) = existing {
        // Registering a folder again renames it only when a name is given.
        sqlx::query(
            "UPDATE design_files SET name = COALESCE(?1, name), updated_at = ?2 WHERE id = ?3",
        )
        .bind(given_name)
        .bind(now_iso())
        .bind(&id)
        .execute(pool.as_ref())
        .await?;
        return load_file(pool.as_ref(), &id).await;
    }
    let id = Uuid::new_v4().to_string();
    let conversation = ConversationManager::new(pool.clone())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Design: {name}"),
        )
        .await?;
    sqlx::query(
        "INSERT INTO design_files (id, name, path, conversation_id, mission_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
    )
    .bind(&id)
    .bind(name)
    .bind(path)
    .bind(&conversation.id)
    .bind(format!("design-{id}"))
    .bind(now_iso())
    .execute(pool.as_ref())
    .await?;
    load_file(pool.as_ref(), &id).await
}

pub(crate) async fn update_file_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    name: &str,
) -> Result<DesignFile> {
    let result = sqlx::query("UPDATE design_files SET name = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(name)
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown design file: {id}")));
    }
    load_file(pool, id).await
}

pub(crate) async fn delete_file_row(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    let file = load_file(pool, id).await?;
    rushdino_agent::mission_folders::retire(pool, &file.mission_id).await?;
    sqlx::query("DELETE FROM design_files WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn touch_file(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE design_files SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "design_tests.rs"]
mod tests;
