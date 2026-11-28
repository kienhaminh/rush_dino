//! Routes for the Design Space (`builtin:design`): design files as folders of SVG and HTML frames,
//! and Main's chat on each file fenced to its folder (docs/features/space-design.md).

use std::fs;
use std::path::{Path, PathBuf};

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use crate::state::AppState;

const DESIGN_SPACE_ID: &str = "design";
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterFileRequest {
    pub path: String,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFileRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct FrameQuery {
    pub path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteeringInput {
    pub run_id: String,
    /// The idempotency key for the steer; a fresh one when the caller sends none.
    pub request_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageRequest {
    pub message: String,
    pub page: Option<String>,
    pub frame: Option<String>,
    pub steering: Option<SteeringInput>,
}

fn require_design_enabled(state: &AppState) -> Result<()> {
    let enabled = state
        .runtime
        .spaces()
        .is_some_and(|spaces| spaces.is_enabled(DESIGN_SPACE_ID));
    if !enabled {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "space_disabled",
            message: "space `design` is off".into(),
        });
    }
    Ok(())
}

fn now_iso() -> String {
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

async fn load_file(pool: &sqlx::SqlitePool, id: &str) -> Result<DesignFile> {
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

/// The design file's folder, re-checked against the folder rules every time it is used.
fn checked_folder(state: &AppState, file: &DesignFile) -> Result<PathBuf> {
    crate::build_project_source::validate_folder(
        &file.path,
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )
}

pub(crate) async fn list_files_rows(pool: &sqlx::SqlitePool) -> Result<Vec<DesignFile>> {
    let rows = sqlx::query(
        "SELECT id, name, path, conversation_id, mission_id, created_at, updated_at \
         FROM design_files ORDER BY updated_at DESC, id ASC",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(map_file).collect())
}

pub(crate) async fn get_file_detail(
    pool: &sqlx::SqlitePool,
    data_dir: &Path,
    id: &str,
) -> Result<Value> {
    let file = load_file(pool, id).await?;
    let (pages, error) = match crate::build_project_source::validate_folder(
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

pub(crate) async fn get_frame_detail(
    pool: &sqlx::SqlitePool,
    data_dir: &Path,
    id: &str,
    frame_path: &str,
) -> Result<Value> {
    let file = load_file(pool, id).await?;
    let folder = crate::build_project_source::validate_folder(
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

pub async fn list_files(State(state): State<AppState>) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    let items = list_files_rows(state.pool().as_ref()).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn register_file(
    State(state): State<AppState>,
    Json(payload): Json<RegisterFileRequest>,
) -> Result<Json<DesignFile>> {
    require_design_enabled(&state)?;
    let folder = crate::build_project_source::validate_folder(
        payload.path.trim(),
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )?;
    let path = folder.to_string_lossy().into_owned();
    let given = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let name = given
        .or_else(|| folder.file_name().and_then(|name| name.to_str()))
        .unwrap_or("Design file")
        .to_owned();
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM design_files WHERE path = ?1")
            .bind(&path)
            .fetch_optional(state.pool().as_ref())
            .await?;
    if let Some(id) = existing {
        // Registering a folder again renames it only when a name is given.
        sqlx::query(
            "UPDATE design_files SET name = COALESCE(?1, name), updated_at = ?2 WHERE id = ?3",
        )
        .bind(given)
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
        return Ok(Json(load_file(state.pool().as_ref(), &id).await?));
    }
    let id = Uuid::new_v4().to_string();
    let conversation = ConversationManager::new(state.pool())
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
    .bind(&name)
    .bind(&path)
    .bind(&conversation.id)
    .bind(format!("design-{id}"))
    .bind(now_iso())
    .execute(state.pool().as_ref())
    .await?;
    Ok(Json(load_file(state.pool().as_ref(), &id).await?))
}

pub async fn update_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateFileRequest>,
) -> Result<Json<DesignFile>> {
    require_design_enabled(&state)?;
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("design file name is required".into()));
    }
    let result = sqlx::query("UPDATE design_files SET name = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(name)
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown design file: {id}")));
    }
    Ok(Json(load_file(state.pool().as_ref(), &id).await?))
}

pub async fn delete_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    let file = load_file(state.pool().as_ref(), &id).await?;
    rushdino_agent::mission_folders::retire(state.pool().as_ref(), &file.mission_id).await?;
    sqlx::query("DELETE FROM design_files WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn get_file(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    Ok(Json(
        get_file_detail(state.pool().as_ref(), &state.config().data_dir, &id).await?,
    ))
}

pub async fn get_frame(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<FrameQuery>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    Ok(Json(
        get_frame_detail(
            state.pool().as_ref(),
            &state.config().data_dir,
            &id,
            &query.path,
        )
        .await?,
    ))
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

fn design_prompt(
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

pub async fn send_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendMessageRequest>,
) -> Result<Json<Value>> {
    require_design_enabled(&state)?;
    let message = payload.message.trim();
    if message.is_empty() {
        return Err(AppError::Validation("message is required".into()));
    }
    let file = load_file(state.pool().as_ref(), &id).await?;
    if let Some(steering) = payload.steering {
        let request_id = steering
            .request_id
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let snapshot = state
            .engine()?
            .steer_run(&steering.run_id, &request_id, message)
            .await?;
        return Ok(Json(json!({ "file": file, "run": snapshot })));
    }

    // Every turn on this mission works in, and writes only to, the design file's folder;
    // re-checked here so a folder removed or moved since registration never runs unfenced.
    let folder = checked_folder(&state, &file)?;
    rushdino_agent::mission_folders::pin(state.pool().as_ref(), &file.mission_id, &folder).await?;
    let prompt = design_prompt(
        &file,
        &folder,
        payload.page.as_deref(),
        payload.frame.as_deref(),
        message,
    );
    let owner = state.operator.principal().id;
    let logical_owner =
        rushdino_common::digest::sha256_hex(json!([owner, Value::Null]).to_string());
    let request_id = Uuid::new_v4().to_string();
    let admission = crate::run_operations::start_with_mission(
        state.runtime.as_ref(),
        &logical_owner,
        None,
        &request_id,
        crate::run_operations::StartRunInput {
            message: prompt,
            conversation_id: Some(file.conversation_id.clone()),
            session_id: None,
            profile_id: None,
            model: None,
            thinking_mode: None,
            skill_names: vec!["design-workflow".to_owned()],
        },
        Some(file.mission_id.clone()),
    )
    .await?;
    let data = match (admission.status, admission.data) {
        (CommandStatus::Accepted | CommandStatus::Succeeded, Some(data)) => data,
        _ => {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "run_admission_unknown",
                message: format!("Run admission outcome is unknown for request {request_id}."),
            });
        }
    };
    let run = state.runtime.agent_runtime().get_run(&data.run.id).await?;
    sqlx::query("UPDATE design_files SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    Ok(Json(json!({
        "file": load_file(state.pool().as_ref(), &id).await?,
        "run": serde_json::to_value(run).unwrap_or(json!({ "id": data.run.id })),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_root_frames_then_page_folders_and_skips_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("Cover.svg"), "<svg/>").unwrap();
        fs::write(root.join("DESIGN.md"), "rules").unwrap();
        fs::write(root.join(".hidden.svg"), "<svg/>").unwrap();
        fs::create_dir(root.join("Landing")).unwrap();
        fs::write(root.join("Landing/Hero B.html"), "<html/>").unwrap();
        fs::write(root.join("Landing/Hero A.svg"), "<svg/>").unwrap();
        fs::create_dir(root.join("Empty")).unwrap();
        fs::write(root.join("Empty/notes.txt"), "x").unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".git/x.svg"), "<svg/>").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("Landing"), root.join("Linked")).unwrap();

        let pages = list_pages(root);
        let names: Vec<_> = pages.iter().map(|page| page.name.as_str()).collect();
        assert_eq!(names, [ROOT_PAGE, "Landing"]);
        assert_eq!(pages[0].folder, "");
        assert_eq!(pages[1].folder, "Landing");
        assert_eq!(pages[0].frames[0].path, "Cover.svg");
        let landing: Vec<_> = pages[1].frames.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(landing, ["Landing/Hero A.svg", "Landing/Hero B.html"]);
        assert_eq!(pages[1].frames[1].kind, FrameKind::Html);
        assert_eq!(pages[1].frames[1].name, "Hero B");
    }

    #[test]
    fn serves_only_listed_frames() {
        let dir = tempfile::tempdir().unwrap();
        let root = &dir.path().canonicalize().unwrap();
        fs::create_dir(root.join("Landing")).unwrap();
        fs::write(root.join("Landing/Hero.svg"), "<svg/>").unwrap();
        fs::write(root.join("secret.txt"), "x").unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("o.svg"), "<svg/>").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("o.svg"), root.join("Landing/o.svg"))
            .unwrap();

        let (frame, full) = find_frame(root, "Landing/Hero.svg").unwrap();
        assert_eq!(frame.page, "Landing");
        assert_eq!(full, root.join("Landing").join("Hero.svg"));
        for refused in [
            "secret.txt",
            "../secret.txt",
            "Landing/../secret.txt",
            "Landing/o.svg",
            "/etc/hosts",
            "Landing//Hero.svg",
        ] {
            assert!(find_frame(root, refused).is_err(), "{refused} was served");
        }
        assert_eq!(
            read_frame_text(root, &full, "Landing/Hero.svg").unwrap(),
            "<svg/>"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_frame_swapped_for_a_link_after_listing_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir(root.join("Landing")).unwrap();
        fs::write(root.join("Landing/Hero.svg"), "<svg/>").unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("Hero.svg"), "secret").unwrap();
        let (_, full) = find_frame(&root, "Landing/Hero.svg").unwrap();

        // The file itself becomes a link.
        fs::remove_file(&full).unwrap();
        std::os::unix::fs::symlink(outside.path().join("Hero.svg"), &full).unwrap();
        assert!(read_frame_text(&root, &full, "Landing/Hero.svg").is_err());

        // The page folder becomes a link.
        fs::remove_file(&full).unwrap();
        fs::remove_dir(root.join("Landing")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("Landing")).unwrap();
        assert!(read_frame_text(&root, &full, "Landing/Hero.svg").is_err());
    }

    #[test]
    fn prompt_names_selection_without_breaking_the_header() {
        let file = DesignFile {
            id: "f1".into(),
            name: "Landing | x]".into(),
            path: "/d".into(),
            conversation_id: "c".into(),
            mission_id: "design-f1".into(),
            created_at: String::new(),
            updated_at: String::new(),
        };
        let prompt = design_prompt(
            &file,
            Path::new("/d"),
            Some("Landing"),
            Some("Hero ]B\n"),
            "Make it darker",
        );
        let header = prompt.lines().next().unwrap();
        assert_eq!(
            header,
            "[Design file: Landing   x  | Folder: /d | Page: Landing | Frame: Hero  B | Mission: design-f1]"
        );
        assert!(prompt.ends_with("\n\nMake it darker"));
        let none = design_prompt(&file, Path::new("/d"), None, Some("  "), "hi");
        assert!(none.contains("Page: (none) | Frame: (none)"));
    }
}
