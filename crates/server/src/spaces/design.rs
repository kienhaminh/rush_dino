//! Domain logic for the Design Space (`builtin:design`): design files as folders of SVG and
//! HTML frames, listing pages, and safe frame text reading (docs/features/space-design.md).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

use crate::run_operations::SteeringInput;
use crate::runtime_state::RuntimeState;
use crate::spaces::project_source;
use crate::spaces::shared::{
    mission_lifecycle::retire_mission,
    turns::{require_turn_message, submit_or_steer_turn, SpaceTurnInput},
};

use super::now_iso;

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

/// Request payload for sending or steering a Design Space turn on a file.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignMessageRequest {
    pub message: String,
    pub page: Option<String>,
    pub frame: Option<String>,
    pub steering: Option<SteeringInput>,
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

fn map_file(row: &sqlx::sqlite::SqliteRow) -> Result<DesignFile> {
    Ok(DesignFile {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        path: row.try_get("path")?,
        conversation_id: row.try_get("conversation_id")?,
        mission_id: row.try_get("mission_id")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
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
    map_file(&row)
}

pub async fn list_files_rows(pool: &sqlx::SqlitePool) -> Result<Vec<DesignFile>> {
    let rows = sqlx::query(
        "SELECT id, name, path, conversation_id, mission_id, created_at, updated_at \
         FROM design_files ORDER BY updated_at DESC, id ASC",
    )
    .fetch_all(pool)
    .await?;
    rows.iter().map(map_file).collect()
}

pub async fn get_file_detail(pool: &sqlx::SqlitePool, data_dir: &Path, id: &str) -> Result<Value> {
    let file = load_file(pool, id).await?;
    let file_path = file.path.clone();
    let data_dir = data_dir.to_path_buf();
    let home_dir = dirs::home_dir();
    let (pages, error) = tokio::task::spawn_blocking(move || {
        match crate::spaces::project_source::validate_folder(
            &file_path,
            &data_dir,
            home_dir.as_deref(),
        ) {
            Ok(folder) => (list_pages(&folder), None),
            Err(err) => (Vec::new(), Some(err.to_string())),
        }
    })
    .await
    .map_err(|err| AppError::Agent(err.to_string()))?;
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
    let file_path = file.path.clone();
    let data_dir = data_dir.to_path_buf();
    let home_dir = dirs::home_dir();
    let frame_path = frame_path.trim().to_owned();
    let (frame, content) = tokio::task::spawn_blocking(move || -> Result<(DesignFrame, String)> {
        let folder = crate::spaces::project_source::validate_folder(
            &file_path,
            &data_dir,
            home_dir.as_deref(),
        )?;
        let (frame, full) = find_frame(&folder, &frame_path)?;
        if frame.bytes > MAX_FRAME_BYTES {
            return Err(AppError::Validation(format!(
                "frame `{}` is over 2 MB and is not drawn",
                frame.path
            )));
        }
        let content = read_frame_text(&folder, &full, &frame.path)?;
        Ok((frame, content))
    })
    .await
    .map_err(|err| AppError::Agent(err.to_string()))??;
    Ok(json!({ "frame": frame, "content": content }))
}

#[derive(Clone)]
pub(crate) struct DesignStore {
    pool: Arc<sqlx::SqlitePool>,
    data_dir: PathBuf,
}

impl DesignStore {
    pub(crate) fn new(pool: Arc<sqlx::SqlitePool>, data_dir: PathBuf) -> Self {
        Self { pool, data_dir }
    }

    pub(crate) async fn list_files(&self) -> Result<Vec<DesignFile>> {
        list_files_rows(self.pool.as_ref()).await
    }

    pub(crate) async fn register_file(
        &self,
        raw_path: &str,
        raw_name: Option<&str>,
    ) -> Result<DesignFile> {
        let folder =
            project_source::validate_folder(raw_path.trim(), &self.data_dir, dirs::home_dir().as_deref())?;
        let path = folder.to_string_lossy().into_owned();
        let given = raw_name.map(str::trim).filter(|name| !name.is_empty());
        let name = given
            .or_else(|| folder.file_name().and_then(|name| name.to_str()))
            .unwrap_or("Design file")
            .to_owned();
        register_file_row(&self.pool, &name, given, &path).await
    }

    pub(crate) async fn update_file(&self, id: &str, raw_name: &str) -> Result<DesignFile> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(AppError::Validation("design file name is required".into()));
        }
        update_file_row(self.pool.as_ref(), id, name).await
    }

    pub(crate) async fn delete_file(
        &self,
        background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
        id: &str,
    ) -> Result<()> {
        delete_file_row(self.pool.as_ref(), background_processes, id).await
    }

    pub(crate) async fn get_file(&self, id: &str) -> Result<Value> {
        get_file_detail(self.pool.as_ref(), &self.data_dir, id).await
    }

    pub(crate) async fn get_frame(&self, id: &str, frame_path: &str) -> Result<Value> {
        get_frame_detail(self.pool.as_ref(), &self.data_dir, id, frame_path).await
    }

    pub(crate) async fn send_message(
        &self,
        runtime: &RuntimeState,
        operator_id: &str,
        id: &str,
        payload: DesignMessageRequest,
    ) -> Result<Value> {
        send_design_file_message(runtime, operator_id, id, payload).await
    }
}

/// Reads at most [`MAX_FRAME_BYTES`] of a regular file as UTF-8, verified strictly inside `folder`.
fn read_frame_text(folder: &Path, full: &Path, relative: &str) -> Result<String> {
    use std::io::Read;
    let unreadable = |err: &dyn std::fmt::Display| {
        AppError::Validation(format!("frame `{relative}` is not readable text: {err}"))
    };
    let canonical_folder = folder.canonicalize().map_err(|err| unreadable(&err))?;
    let (file, _) = crate::spaces::open_verified_file_inside(&canonical_folder, full, relative, false)?;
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

pub(crate) async fn delete_file_row(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    id: &str,
) -> Result<()> {
    let file = load_file(pool, id).await?;
    retire_mission(pool, background_processes, &file.mission_id).await?;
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

pub(crate) fn design_prompt(
    file: &DesignFile,
    folder: &Path,
    page: Option<&str>,
    frame: Option<&str>,
    message: &str,
) -> String {
    // Every value stays on the header line and inside its own field.
    let clean = |value: &str| value.replace(['|', ']', '\n', '\r'], " ");
    let selection = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(clean)
            .unwrap_or_else(|| "(none)".to_owned())
    };
    format!(
        "[Design file: {name} | Folder: {folder} | Page: {page} | Frame: {frame} | Mission: {mission}]\n\n{message}",
        name = clean(&file.name),
        folder = clean(&folder.to_string_lossy()),
        page = selection(page),
        frame = selection(frame),
        mission = file.mission_id,
    )
}

pub(crate) async fn send_design_file_message(
    runtime: &RuntimeState,
    operator_id: &str,
    id: &str,
    payload: DesignMessageRequest,
) -> Result<Value> {
    let message = require_turn_message(&payload.message)?;
    let steering = payload.steering;
    let pool = runtime.pool();
    let file = load_file(pool.as_ref(), id).await?;
    let (prompt, fenced_folder) = if steering.is_none() {
        // Every turn on this mission works in, and writes only to, the design file's folder;
        // re-checked here so a folder removed or moved since registration never runs unfenced.
        let folder = project_source::validate_folder(
            &file.path,
            &runtime.config().data_dir,
            dirs::home_dir().as_deref(),
        )?;
        let prompt = design_prompt(
            &file,
            &folder,
            payload.page.as_deref(),
            payload.frame.as_deref(),
            message,
        );
        (prompt, Some(folder))
    } else {
        (String::new(), None)
    };
    let outcome = submit_or_steer_turn(
        runtime,
        operator_id,
        SpaceTurnInput {
            conversation_id: file.conversation_id.clone(),
            message: message.to_owned(),
            prompt,
            steering,
            skill_name: "design-workflow",
            mission_id: Some(file.mission_id.clone()),
            fenced_folder,
            memory_project_id: None,
        },
    )
    .await?;
    if outcome.steered {
        return Ok(json!({ "file": file, "run": outcome.run }));
    }
    touch_file(pool.as_ref(), id).await?;
    Ok(json!({
        "file": load_file(pool.as_ref(), id).await?,
        "run": outcome.run,
    }))
}

#[cfg(test)]
#[path = "design_tests.rs"]
mod tests;
