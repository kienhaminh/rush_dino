//! The Space store: Spaces and their folders, the operator's file operations, each opened file's
//! team chat (one conversation and mission per file, pinned to the Space folder), the Results the
//! bots saved, and who is working where.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_agent::{AgentMessage, AgentMessageStore, BotTask, BotTaskStore};
use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

use super::files::{self, TreeEntry};
use super::folders;
use super::git;
use super::kinds::{self, FileKind, NewFileKind};
use super::now_iso;
use super::turns::{require_turn_message, retire_mission, submit_or_steer_turn, FileTurn};
use crate::run_operations::SteeringInput;
use crate::runtime_state::RuntimeState;

/// The editor recorded for writes the operator makes.
pub const OPERATOR_EDITOR: &str = "operator";
pub(super) const PERSONAL_SPACE_ID: &str = "00000000-0000-4000-8000-000000000001";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub name: String,
    pub path: String,
    pub managed: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// An opened file: its team chat's conversation and mission.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceFile {
    pub id: String,
    pub space_id: String,
    pub path: String,
    pub kind: FileKind,
    pub conversation_id: String,
    pub mission_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl SpaceFile {
    /// The board label the file's tasks carry, named in every turn's header.
    pub fn board_label(&self) -> String {
        format!("space-file:{}", self.id)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRun {
    pub id: String,
    pub state: String,
}

/// A file window's state: the file, its board tasks, the team's posts and any running turn.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_check: Option<Value>,
    pub file: SpaceFile,
    pub tasks: Vec<BotTask>,
    pub team_messages: Vec<AgentMessage>,
    pub active_run: Option<ActiveRun>,
}

/// Something the bots made for a Space.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceResult {
    pub id: String,
    pub space_id: String,
    pub title: String,
    pub path: Option<String>,
    pub url: Option<String>,
    /// The file's kind, `link` for a URL, or `chat` for a result that is only its conversation.
    pub kind: String,
    pub summary: String,
    pub bot_id: Option<String>,
    pub bot_name: Option<String>,
    pub conversation_id: Option<String>,
    pub conversation_title: Option<String>,
    pub created_at: String,
    /// Immutable delivered files, absent on older path-only Results.
    pub manifest: Option<Vec<ResultFile>>,
    pub sources: Option<Vec<String>>,
    pub knowledge_reads: Option<serde_json::Value>,
    pub skill_reads: Option<serde_json::Value>,
    pub run_id: Option<String>,
    pub operation_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultFile {
    pub path: String,
    pub source_id: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct NewResult {
    pub title: String,
    pub path: Option<String>,
    pub url: Option<String>,
    pub summary: String,
    pub bot_id: Option<String>,
    pub conversation_id: Option<String>,
}

/// A bot working on one of the Space's files right now.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    pub bot_id: String,
    pub bot_name: Option<String>,
    pub path: String,
    pub conversation_id: String,
    /// `running` (Main's turn on the file) or the team post's state (`pending`, `processing`).
    pub state: String,
    pub run_id: Option<String>,
}

/// A message (or steering) on one file of a Space.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileMessageRequest {
    pub path: String,
    pub message: String,
    pub request_id: Option<String>,
    /// What the operator has selected in the file's editor (a frame, a bar range, a paragraph).
    pub selection: Option<String>,
    #[schemars(skip)]
    pub steering: Option<SteeringInput>,
}

fn map_space(row: &sqlx::sqlite::SqliteRow) -> Result<Space> {
    Ok(Space {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        path: row.try_get("path")?,
        managed: row.try_get("managed")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn map_file(row: &sqlx::sqlite::SqliteRow) -> Result<SpaceFile> {
    let path: String = row.try_get("path")?;
    Ok(SpaceFile {
        id: row.try_get("id")?,
        space_id: row.try_get("space_id")?,
        kind: kinds::kind_of(&path),
        path,
        conversation_id: row.try_get("conversation_id")?,
        mission_id: row.try_get("mission_id")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

const SPACE_COLUMNS: &str = "id, name, path, managed, created_at, updated_at";
const FILE_COLUMNS: &str =
    "id, space_id, path, conversation_id, mission_id, created_at, updated_at";

async fn load_space(conn: &mut SqliteConnection, id: &str) -> Result<Space> {
    let row = sqlx::query(&format!("SELECT {SPACE_COLUMNS} FROM spaces WHERE id = ?1"))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown Space: {id}")))?;
    map_space(&row)
}

async fn find_file(pool: &SqlitePool, space_id: &str, path: &str) -> Result<Option<SpaceFile>> {
    let row = sqlx::query(&format!(
        "SELECT {FILE_COLUMNS} FROM space_files WHERE space_id = ?1 AND path = ?2"
    ))
    .bind(space_id)
    .bind(path)
    .fetch_optional(pool)
    .await?;
    row.as_ref().map(map_file).transpose()
}

/// Adds the folder `path` as a Space, or returns the Space it already is (renamed when
/// `given_name` is set).
pub(crate) async fn insert_space(
    conn: &mut SqliteConnection,
    name: &str,
    given_name: Option<&str>,
    path: &str,
) -> Result<Space> {
    let existing: Option<String> = sqlx::query_scalar("SELECT id FROM spaces WHERE path = ?1")
        .bind(path)
        .fetch_optional(&mut *conn)
        .await?;
    if let Some(id) = existing {
        sqlx::query("UPDATE spaces SET name = COALESCE(?1, name), updated_at = ?2 WHERE id = ?3")
            .bind(given_name)
            .bind(now_iso())
            .bind(&id)
            .execute(&mut *conn)
            .await?;
        return load_space(conn, &id).await;
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO spaces (id, name, path, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
    )
    .bind(&id)
    .bind(name)
    .bind(path)
    .bind(now_iso())
    .execute(&mut *conn)
    .await?;
    load_space(conn, &id).await
}

#[derive(Clone)]
pub(crate) struct SpaceStore {
    pool: Arc<SqlitePool>,
    data_dir: PathBuf,
}

impl SpaceStore {
    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    async fn is_local(&self, id: &str, path: &str) -> Result<bool> {
        let mut parts = Path::new(path.trim().trim_matches('/')).components();
        let first = parts.find(|part| !matches!(part, std::path::Component::CurDir));
        if first.is_some_and(|p| p.as_os_str().eq_ignore_ascii_case("@local")) {
            return super::hybrid::linked(&self.pool, id).await;
        }
        Ok(false)
    }

    async fn server_path(&self, id: &str, path: &str) -> Result<()> {
        if self.is_local(id, path).await? {
            return Err(AppError::Validation(
                "This item is on the linked computer. Only its metadata is on this server.".into(),
            ));
        }
        Ok(())
    }

    async fn item_exists(&self, id: &str, folder: &Path, path: &str) -> Result<bool> {
        if self.is_local(id, path).await? {
            return Ok(path != "@local" && super::hybrid::exists(&self.pool, id, path).await?);
        }
        files::exists(folder, path).await
    }

    pub(crate) fn new(pool: Arc<SqlitePool>, data_dir: PathBuf) -> Self {
        Self { pool, data_dir }
    }

    /// The Space's folder, checked again on every use: a folder moved or swapped since it was
    /// added never serves files or runs a turn.
    pub(super) fn folder(&self, space: &Space) -> Result<PathBuf> {
        if space.managed {
            let id = Uuid::parse_str(&space.id)
                .map_err(|_| AppError::Validation("invalid managed Space id".into()))?;
            let expected = self
                .data_dir
                .canonicalize()?
                .join("space-files")
                .join(id.to_string());
            let actual = expected.canonicalize().map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => AppError::Refused {
                    kind: rushdino_common::RefusalKind::Invalid,
                    code: "space_folder_missing",
                    message: "This Space’s files are unavailable.".into(),
                },
                _ => err.into(),
            })?;
            if expected != Path::new(&space.path) || actual != expected || !expected.is_dir() {
                return Err(AppError::Validation(
                    "the managed Space storage is unavailable".into(),
                ));
            }
            return Ok(expected);
        }
        let folder =
            folders::validate_folder(&space.path, &self.data_dir, dirs::home_dir().as_deref())?;
        // The path was stored canonical, as mission folders are; a folder (or one above it)
        // replaced by a link now resolves elsewhere.
        if folder != Path::new(&space.path) {
            return Err(AppError::Validation(format!(
                "the Space folder `{}` now leads to `{}`; add the folder again if that is intended",
                space.path,
                folder.display()
            )));
        }
        Ok(folder)
    }

    async fn space_and_folder(&self, id: &str) -> Result<(Space, PathBuf)> {
        let space = self.get(id).await?;
        let folder = self.folder(&space)?;
        Ok((space, folder))
    }

    pub(crate) async fn list(&self) -> Result<Vec<Space>> {
        let rows = sqlx::query(&format!(
            "SELECT {SPACE_COLUMNS} FROM spaces ORDER BY updated_at DESC, id ASC"
        ))
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_space).collect()
    }

    pub(crate) async fn get(&self, id: &str) -> Result<Space> {
        let mut conn = self.pool.acquire().await?;
        load_space(&mut conn, id).await
    }

    pub(crate) async fn id_for_folder(&self, folder: &Path) -> Result<String> {
        // Mission admission already pinned a canonical path. Looking it up verbatim
        // keeps its identity when the folder is offline or later becomes a symlink.
        sqlx::query_scalar("SELECT id FROM spaces WHERE path = ?1")
            .bind(folder.to_string_lossy().as_ref())
            .fetch_optional(self.pool.as_ref())
            .await?
            .ok_or_else(|| {
                AppError::NotFound("the Space for this turn is no longer available".into())
            })
    }

    /// A Space's name is a display label. Its storage and identity survive renames.
    pub(crate) async fn create(&self, raw_name: &str) -> Result<Space> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(AppError::Validation("Space name is required".into()));
        }
        self.create_managed(&Uuid::new_v4().to_string(), name).await
    }

    fn managed_parent(&self) -> Result<PathBuf> {
        let parent = self.data_dir.canonicalize()?.join("space-files");
        match std::fs::create_dir(&parent) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
        if parent.canonicalize()? != parent || !parent.is_dir() {
            return Err(AppError::Validation(
                "invalid managed Space storage directory".into(),
            ));
        }
        Ok(parent)
    }

    /// Ensures a single personal root without adopting an existing unowned directory.
    pub(crate) async fn personal(&self) -> Result<Space> {
        self.create_managed(PERSONAL_SPACE_ID, "My Space").await
    }

    async fn create_managed(&self, id: &str, name: &str) -> Result<Space> {
        let parent = self.managed_parent()?;
        let path = parent.join(id);
        // Serialize the directory and database allocation across concurrent requests.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if id == PERSONAL_SPACE_ID {
            let existing =
                sqlx::query(&format!("SELECT {SPACE_COLUMNS} FROM spaces WHERE id = ?1"))
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?;
            if let Some(row) = existing {
                let space = map_space(&row)?;
                if !space.managed {
                    return Err(AppError::Validation("invalid personal Space record".into()));
                }
                self.folder(&space)?;
                tx.commit().await?;
                return Ok(space);
            }
        }
        sqlx::query(
            "INSERT INTO spaces (id, name, path, managed, created_at, updated_at) VALUES (?1, ?2, ?3, 1, ?4, ?4)",
        )
        .bind(id)
        .bind(name)
        .bind(path.to_string_lossy().as_ref())
        .bind(now_iso())
        .execute(&mut *tx)
        .await?;
        let space = load_space(&mut tx, id).await?;
        std::fs::create_dir(&path)?;
        if let Err(err) = tx.commit().await {
            let _ = std::fs::remove_dir(&path);
            return Err(err.into());
        }
        Ok(space)
    }

    /// Adds a folder as a Space (or renames it, when it is one already and a name is given).
    /// Only the operator does this: it grants the bots write access to the folder.
    pub(crate) async fn add(&self, raw_path: &str, raw_name: Option<&str>) -> Result<Space> {
        let folder =
            folders::validate_folder(raw_path.trim(), &self.data_dir, dirs::home_dir().as_deref())?;
        let path = folder.to_string_lossy().into_owned();
        let given = raw_name.map(str::trim).filter(|name| !name.is_empty());
        let name = given
            .or_else(|| folder.file_name().and_then(|name| name.to_str()))
            .unwrap_or("Space")
            .to_owned();
        let mut conn = self.pool.acquire().await?;
        insert_space(&mut conn, &name, given, &path).await
    }

    pub(crate) async fn rename(&self, id: &str, raw_name: &str) -> Result<Space> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(AppError::Validation("Space name is required".into()));
        }
        let result = sqlx::query("UPDATE spaces SET name = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(name)
            .bind(now_iso())
            .bind(id)
            .execute(self.pool.as_ref())
            .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("unknown Space: {id}")));
        }
        self.get(id).await
    }

    /// Removes the Space with its file rows, Results and edit marks, stopping every turn working
    /// on its files. The folder and its files are never touched, and the files' conversations stay
    /// as chat history.
    pub(crate) async fn remove(
        &self,
        background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
        id: &str,
    ) -> Result<()> {
        if id == PERSONAL_SPACE_ID {
            return Err(AppError::Validation(
                "the personal Space cannot be removed".into(),
            ));
        }
        self.get(id).await?;
        // Rows go first, in one transaction, so no file can be opened in this Space once its
        // missions are collected; then every collected mission is retired.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let missions: Vec<String> =
            sqlx::query_scalar("SELECT mission_id FROM space_files WHERE space_id = ?1")
                .bind(id)
                .fetch_all(&mut *tx)
                .await?;
        for table in ["space_files", "space_results", "space_edits"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE space_id = ?1"))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("DELETE FROM spaces WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        for mission in missions {
            retire_mission(self.pool.as_ref(), background_processes, &mission).await?;
        }
        Ok(())
    }

    /// Subfolders of a folder on the machine, for the Add Space picker.
    pub(crate) fn browse(&self, path: Option<&str>, show_hidden: bool) -> Result<Value> {
        let result = folders::browse_folders(
            path,
            &self.data_dir,
            dirs::home_dir().as_deref(),
            show_hidden,
        )?;
        Ok(serde_json::to_value(result).unwrap_or(Value::Null))
    }

    /// The Space's tree, each entry marked with who last wrote it through RushDino.
    pub(crate) async fn tree(&self, id: &str) -> Result<Value> {
        let (space, folder) = self.space_and_folder(id).await?;
        let mut tree = files::list_tree(&folder, !space.managed).await?;
        let editors: Vec<(String, String)> =
            sqlx::query_as("SELECT path, editor FROM space_edits WHERE space_id = ?1")
                .bind(id)
                .fetch_all(self.pool.as_ref())
                .await?;
        let editors: std::collections::HashMap<String, String> = editors.into_iter().collect();
        for entry in &mut tree.entries {
            entry.last_editor = editors.get(&entry.path).cloned();
        }
        let mut entries: Vec<Value> = tree.entries.into_iter().map(|entry| json!(entry)).collect();
        super::hybrid::append_tree(&self.pool, id, &mut entries).await?;
        Ok(json!({
            "space": space,
            "entries": entries,
            "truncated": tree.truncated,
        }))
    }

    async fn with_editor(&self, id: &str, mut entry: TreeEntry) -> Result<TreeEntry> {
        entry.last_editor =
            sqlx::query_scalar("SELECT editor FROM space_edits WHERE space_id = ?1 AND path = ?2")
                .bind(id)
                .bind(&entry.path)
                .fetch_optional(self.pool.as_ref())
                .await?;
        Ok(entry)
    }

    /// Publish an existing bot output without granting the bot the operator's file picker.
    pub(crate) async fn import_artifact(
        &self,
        id: &str,
        parent: &str,
        source: &str,
        workspace: Option<&Path>,
        fenced: bool,
        bot: &str,
    ) -> Result<TreeEntry> {
        self.server_path(id, parent).await?;
        if parent.trim().trim_matches('/').is_empty() {
            for path in [Path::new(source)] {
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    self.server_path(id, name).await?;
                }
            }
        }
        let (_, dest) = self.space_and_folder(id).await?;
        let runtime = self.data_dir.canonicalize()?;
        let documents = runtime.join("documents");
        let workspace = workspace.map(Path::canonicalize).transpose()?;
        let base = workspace.as_deref().unwrap_or(&runtime);
        let source = base.join(source).canonicalize()?;
        let allowed = if !fenced && source.starts_with(&documents) {
            documents
        } else if let Some(workspace) =
            workspace.filter(|w| !runtime.starts_with(w) && source.starts_with(w))
        {
            workspace
        } else {
            return Err(AppError::Validation(
                "publish a file from the bot's workspace or generated documents".into(),
            ));
        };
        let entry = files::copy_artifact(&dest, parent, source, allowed).await?;
        self.record_edit(id, &entry.path, bot).await?;
        self.with_editor(id, entry).await
    }

    async fn record_edit(&self, id: &str, path: &str, editor: &str) -> Result<()> {
        let now = now_iso();
        sqlx::query(
            "INSERT INTO space_edits (space_id, path, editor, edited_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(space_id, path) DO UPDATE SET editor = excluded.editor, \
             edited_at = excluded.edited_at",
        )
        .bind(id)
        .bind(path)
        .bind(editor)
        .bind(&now)
        .execute(self.pool.as_ref())
        .await?;
        // A file inside a canvas also marks the canvas.
        if let Some(canvas) = kinds::canvas_root(path).filter(|canvas| canvas != path) {
            Box::pin(self.record_edit(id, &canvas, editor)).await?;
        }
        sqlx::query("UPDATE spaces SET updated_at = ?1 WHERE id = ?2")
            .bind(&now)
            .bind(id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    /// One file's text (or that it is binary), with its kind.
    pub(crate) async fn read(&self, id: &str, raw_path: &str) -> Result<Value> {
        self.server_path(id, raw_path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let content = files::read_file(&folder, raw_path).await?;
        Ok(json!({ "kind": kinds::kind_of_file(&content.path), "file": content }))
    }

    pub(crate) async fn write(
        &self,
        id: &str,
        raw_path: &str,
        content: String,
        expected_modified_at: Option<String>,
        editor: &str,
    ) -> Result<TreeEntry> {
        self.server_path(id, raw_path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let writer = if editor == OPERATOR_EDITOR {
            files::Writer::Operator
        } else {
            files::Writer::Bot
        };
        let entry =
            files::write_file(&folder, raw_path, content, expected_modified_at, writer).await?;
        self.record_edit(id, &entry.path, editor).await?;
        self.with_editor(id, entry).await
    }

    pub(crate) async fn write_video_edit(
        &self,
        id: &str,
        path: &str,
        content: String,
        modified_at: String,
        digest: String,
        editor: &str,
    ) -> Result<TreeEntry> {
        self.server_path(id, path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let entry = files::write_video_edit(&folder, path, content, modified_at, digest).await?;
        self.record_edit(id, &entry.path, editor).await?;
        self.with_editor(id, entry).await
    }

    pub(crate) async fn write_cas(
        &self,
        id: &str,
        path: &str,
        content: String,
        expected_revision: Option<&str>,
        editor: &str,
    ) -> Result<(TreeEntry, String)> {
        self.server_path(id, path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let (entry, digest) =
            files::write_cas(&folder, path, content, expected_revision.map(str::to_owned)).await?;
        self.record_edit(id, &entry.path, editor).await?;
        Ok((self.with_editor(id, entry).await?, digest))
    }

    pub(crate) async fn markdown_copy(
        &self,
        id: &str,
        path: &str,
        editor: &str,
    ) -> Result<TreeEntry> {
        self.server_path(id, path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let entry = files::markdown_copy(&folder, path).await?;
        self.record_edit(id, &entry.path, editor).await?;
        self.with_editor(id, entry).await
    }

    pub(crate) async fn create_folder(
        &self,
        id: &str,
        parent: &str,
        name: &str,
        editor: &str,
    ) -> Result<TreeEntry> {
        self.server_path(id, parent).await?;
        if parent.trim().trim_matches('/').is_empty() {
            self.server_path(id, name).await?;
        }
        let (_, folder) = self.space_and_folder(id).await?;
        let entry = files::create_folder(&folder, parent, name).await?;
        self.record_edit(id, &entry.path, editor).await?;
        self.with_editor(id, entry).await
    }

    pub(crate) async fn create_file(
        &self,
        id: &str,
        parent: &str,
        name: &str,
        kind: NewFileKind,
        editor: &str,
    ) -> Result<TreeEntry> {
        self.server_path(id, parent).await?;
        if parent.trim().trim_matches('/').is_empty() {
            self.server_path(id, name).await?;
        }
        let (_, folder) = self.space_and_folder(id).await?;
        let entry = files::create_file(&folder, parent, name, kind).await?;
        self.record_edit(id, &entry.path, editor).await?;
        self.with_editor(id, entry).await
    }

    /// Copies the operator's local files into the Space.
    pub(crate) async fn import(
        &self,
        id: &str,
        parent: &str,
        sources: Vec<String>,
    ) -> Result<Vec<TreeEntry>> {
        self.server_path(id, parent).await?;
        if parent.trim().trim_matches('/').is_empty() {
            for path in sources.iter().map(Path::new) {
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    self.server_path(id, name).await?;
                }
            }
        }
        let (_, folder) = self.space_and_folder(id).await?;
        let made = files::import(&folder, parent, sources, self.data_dir.clone()).await?;
        self.operator_entries(id, &folder, made).await
    }

    /// Copies files the desktop uploaded (staged by the server) into the Space.
    pub(crate) async fn import_staged(
        &self,
        id: &str,
        parent: &str,
        staged: Vec<PathBuf>,
    ) -> Result<Vec<TreeEntry>> {
        self.server_path(id, parent).await?;
        if parent.trim().trim_matches('/').is_empty() {
            for path in staged.iter().map(PathBuf::as_path) {
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    self.server_path(id, name).await?;
                }
            }
        }
        let (_, folder) = self.space_and_folder(id).await?;
        let made = files::import_staged(&folder, parent, staged).await?;
        self.operator_entries(id, &folder, made).await
    }

    async fn operator_entries(
        &self,
        id: &str,
        folder: &Path,
        made: Vec<String>,
    ) -> Result<Vec<TreeEntry>> {
        let mut entries = Vec::with_capacity(made.len());
        for path in made {
            self.record_edit(id, &path, OPERATOR_EDITOR).await?;
            let entry = files::entry(folder, &path).await?;
            entries.push(self.with_editor(id, entry).await?);
        }
        Ok(entries)
    }

    /// One file of the Space opened to send as it is, with its size.
    pub(crate) async fn open_raw(&self, id: &str, raw_path: &str) -> Result<(std::fs::File, u64)> {
        self.server_path(id, raw_path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        files::open_raw(&folder, raw_path).await
    }

    /// Clones the git repository at `url` into a new folder of `parent` (the user's home when
    /// unset) and adds that folder as a Space.
    pub(crate) async fn clone_repo(
        &self,
        url: &str,
        parent: Option<&str>,
        name: Option<&str>,
    ) -> Result<Space> {
        let url = url.trim();
        let folder_name = git::clone_name(url).ok_or_else(|| {
            AppError::Validation(format!(
                "`{url}` is not a git address a Space can clone; use https://, ssh:// or user@host:path"
            ))
        })?;
        let parent = match parent.map(str::trim).filter(|raw| !raw.is_empty()) {
            Some(raw) => PathBuf::from(raw),
            None => dirs::home_dir()
                .ok_or_else(|| AppError::Validation("choose a folder to clone into".into()))?,
        };
        let parent = parent
            .canonicalize()
            .ok()
            .filter(|path| path.is_dir())
            .ok_or_else(|| AppError::Validation(format!("no folder at `{}`", parent.display())))?;
        if parent.starts_with(self.data_dir.canonicalize()?) {
            return Err(AppError::Validation(
                "a repository cannot be cloned into RushDino's runtime home".into(),
            ));
        }
        let dest = parent.join(files::free_name(&parent, &folder_name));
        git::clone(url, &dest).await.map_err(|message| {
            AppError::Validation(format!("Could not clone `{url}`: {message}"))
        })?;
        match self.add(&dest.to_string_lossy(), name).await {
            Ok(space) => Ok(space),
            Err(err) => {
                // The folder is the clone made just now; nothing else is in it.
                let _ = tokio::fs::remove_dir_all(&dest).await;
                Err(err)
            }
        }
    }

    /// Moves or renames an entry; an opened file keeps its team chat, and its Results and edit
    /// marks follow it.
    pub(crate) async fn move_entry(&self, id: &str, from: &str, to: &str) -> Result<TreeEntry> {
        self.server_path(id, from).await?;
        self.server_path(id, to).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let from = files::clean_path(from)?;
        let entry = files::move_entry(&folder, &from, to).await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Rows left at the target by a file trashed earlier would clash with the moved ones.
        for table in ["space_files", "space_edits"] {
            sqlx::query(&format!(
                "DELETE FROM {table} WHERE space_id = ?1 \
                 AND (path = ?2 OR substr(path, 1, length(?2) + 1) = ?2 || '/')"
            ))
            .bind(id)
            .bind(&entry.path)
            .execute(&mut *tx)
            .await?;
        }
        for table in ["space_files", "space_results", "space_edits"] {
            // The entry itself, and everything under it when it is a folder.
            sqlx::query(&format!(
                "UPDATE {table} SET path = ?1 || substr(path, length(?2) + 1) \
                 WHERE space_id = ?3 AND (path = ?2 OR substr(path, 1, length(?2) + 1) = ?2 || '/')"
            ))
            .bind(&entry.path)
            .bind(&from)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.record_edit(id, &entry.path, OPERATOR_EDITOR).await?;
        self.with_editor(id, entry).await
    }

    /// Moves an entry to the Space's trash. Opened files keep their rows (and chats) so putting
    /// the file back brings its chat back.
    pub(crate) async fn trash(&self, id: &str, raw_path: &str) -> Result<Value> {
        self.server_path(id, raw_path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let path = files::clean_path(raw_path)?;
        let trashed = files::trash_entry(&folder, &path).await?;
        sqlx::query(
            "DELETE FROM space_edits WHERE space_id = ?1 \
             AND (path = ?2 OR substr(path, 1, length(?2) + 1) = ?2 || '/')",
        )
        .bind(id)
        .bind(&path)
        .execute(self.pool.as_ref())
        .await?;
        Ok(json!({ "path": path, "trashedTo": trashed }))
    }

    /// The pages and frames of a canvas.
    pub(crate) async fn canvas(&self, id: &str, raw_path: &str) -> Result<Value> {
        self.server_path(id, raw_path).await?;
        let (_, folder) = self.space_and_folder(id).await?;
        let (rel, canvas) = files::canvas_folder(&folder, raw_path).await?;
        let rel_for_pages = rel.clone();
        let pages =
            tokio::task::spawn_blocking(move || kinds::canvas_pages(&canvas, &rel_for_pages))
                .await
                .map_err(|err| AppError::Agent(err.to_string()))?;
        Ok(json!({ "path": rel, "pages": pages }))
    }

    /// The file's team chat, made the first time it is opened, with its board and team posts.
    pub(crate) async fn open(
        &self,
        runtime: &rushdino_agent::AgentRuntime,
        id: &str,
        raw_path: &str,
    ) -> Result<FileDetail> {
        let file = self.open_row(id, raw_path).await?;
        self.detail_of(runtime, file).await
    }

    /// A file window's state, for a file that was opened before.
    pub(crate) async fn detail(
        &self,
        runtime: &rushdino_agent::AgentRuntime,
        id: &str,
        raw_path: &str,
    ) -> Result<FileDetail> {
        self.get(id).await?;
        let path = files::clean_path(raw_path)?;
        let file = find_file(self.pool.as_ref(), id, &path)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("`{path}` has not been opened yet")))?;
        self.detail_of(runtime, file).await
    }

    async fn detail_of(
        &self,
        runtime: &rushdino_agent::AgentRuntime,
        file: SpaceFile,
    ) -> Result<FileDetail> {
        let tasks = BotTaskStore::new(self.pool.clone())
            .with_label(&file.board_label())
            .await?;
        let team_messages = AgentMessageStore::new(self.pool.clone())
            .list_for_chat_or_mission(&file.conversation_id, &file.mission_id, 100)
            .await?;
        let active_run = super::active_runs(runtime, Some(&file.conversation_id))
            .await
            .remove(&file.conversation_id)
            .map(|(id, state)| ActiveRun { id, state });
        let pending_check = if file.path.starts_with("@local/") {
            super::local_jobs::pending(&self.pool, &file.space_id, Some(&file.path)).await?
        } else {
            None
        };
        Ok(FileDetail {
            pending_check,
            file,
            tasks,
            team_messages,
            active_run,
        })
    }

    async fn open_row(&self, id: &str, raw_path: &str) -> Result<SpaceFile> {
        let (space, folder) = self.space_and_folder(id).await?;
        let path = files::clean_path(raw_path)?;
        // A file inside a canvas shares the canvas's chat.
        let path = kinds::canvas_root(&path).unwrap_or(path);
        if !self.item_exists(id, &folder, &path).await? {
            return Err(AppError::NotFound(format!(
                "no file `{path}` in this Space"
            )));
        }
        if let Some(file) = find_file(self.pool.as_ref(), &space.id, &path).await? {
            return Ok(file);
        }
        let file_id = Uuid::new_v4().to_string();
        let conversation = ConversationManager::new(self.pool.clone())
            .create_owned_conversation(
                LOCAL_CONVERSATION_OWNER_ID,
                "session",
                &format!("{}: {path}", space.name),
            )
            .await?;
        // Two windows opening the same file at once: the second insert is ignored and both read
        // the one row.
        sqlx::query(
            "INSERT OR IGNORE INTO space_files \
             (id, space_id, path, conversation_id, mission_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        )
        .bind(&file_id)
        .bind(&space.id)
        .bind(&path)
        .bind(&conversation.id)
        .bind(format!("space-file-{file_id}"))
        .bind(now_iso())
        .execute(self.pool.as_ref())
        .await?;
        find_file(self.pool.as_ref(), &space.id, &path)
            .await?
            .ok_or_else(|| AppError::Agent(format!("file `{path}` could not be opened")))
    }

    pub(crate) async fn send_message(
        &self,
        runtime: &RuntimeState,
        operator_id: &str,
        id: &str,
        payload: FileMessageRequest,
    ) -> Result<Value> {
        if let Some(request_id) = &payload.request_id {
            if request_id.trim().is_empty() || request_id.len() > 256 {
                return Err(AppError::Validation("invalid requestId".into()));
            }
        }
        let message = require_turn_message(&payload.message)?;
        let file = self.open_row(id, &payload.path).await?;
        let (space, folder) = self.space_and_folder(id).await?;
        // A follow-up can point at a different frame or layer while the team is still working.
        let local = self.is_local(id, &file.path).await?;
        let mut prompt = file_prompt(
            &space,
            &folder,
            &file,
            if local {
                None
            } else {
                payload.selection.as_deref()
            },
            message,
        );
        if local {
            prompt.insert_str(0, "The selected @local item lives on the linked computer. Use the space tool with enqueue_local_check for availability, enqueue_local_read for text and enqueue_local_render for .rdvideo exports. Retrieve results via local_job_status in this chat. Never use the server shell on this path or create a substitute.\n");
        }
        let turn = match payload.steering {
            Some(mut steering) => {
                if let Some(request_id) = payload.request_id {
                    if steering
                        .request_id
                        .as_ref()
                        .is_some_and(|id| id != &request_id)
                    {
                        return Err(AppError::Validation("conflicting requestId values".into()));
                    }
                    steering.request_id = Some(request_id);
                }
                FileTurn::Steer(steering)
            }
            None => FileTurn::Start {
                folder,
                space_id: file.space_id.clone(),
                request_id: payload.request_id,
            },
        };
        let outcome = submit_or_steer_turn(
            runtime,
            operator_id,
            &file.conversation_id,
            &file.mission_id,
            prompt,
            message.to_owned(),
            turn,
        )
        .await?;
        if !outcome.steered {
            let now = now_iso();
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            sqlx::query("UPDATE space_files SET updated_at = ?1 WHERE id = ?2")
                .bind(&now)
                .bind(&file.id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE spaces SET updated_at = ?1 WHERE id = ?2")
                .bind(&now)
                .bind(&file.space_id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        Ok(json!({ "file": file, "run": outcome.run }))
    }

    /// The Space's Results, newest first.
    pub(crate) async fn results(&self, id: &str) -> Result<Vec<SpaceResult>> {
        self.matching_results(id, None, None).await
    }

    pub(crate) async fn matching_results(
        &self,
        id: &str,
        conversation: Option<&str>,
        result_id: Option<&str>,
    ) -> Result<Vec<SpaceResult>> {
        self.get(id).await?;
        let rows = sqlx::query(
            "SELECT r.id, r.space_id, r.title, r.path, r.url, r.summary, r.bot_id, \
             r.conversation_id, r.created_at, b.display_name AS bot_name, c.title AS conversation_title, \
             receipt.manifest_json, receipt.sources_json, receipt.knowledge_reads_json, receipt.skill_reads_json, receipt.run_id, receipt.operation_id \
             FROM space_results r \
             LEFT JOIN context_result_receipts receipt ON receipt.result_id = r.id \
             LEFT JOIN bots b ON b.id = r.bot_id \
             LEFT JOIN conversations c ON c.id = r.conversation_id \
             WHERE r.space_id = ?1 AND (?2 IS NULL OR r.conversation_id = ?2) \
             AND (?3 IS NULL OR r.id = ?3) ORDER BY r.created_at DESC, r.id ASC",
        )
        .bind(id)
        .bind(conversation)
        .bind(result_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter()
            .map(|row| {
                let path: Option<String> = row.try_get("path")?;
                let url: Option<String> = row.try_get("url")?;
                let kind = match (&path, &url) {
                    (Some(path), _) => kinds::kind_of(path).as_str().to_owned(),
                    (None, Some(_)) => "link".to_owned(),
                    (None, None) => "chat".to_owned(),
                };
                Ok(SpaceResult {
                    id: row.try_get("id")?,
                    space_id: row.try_get("space_id")?,
                    title: row.try_get("title")?,
                    path,
                    url,
                    kind,
                    summary: row.try_get("summary")?,
                    bot_id: row.try_get("bot_id")?,
                    bot_name: row
                        .try_get::<Option<String>, _>("bot_name")?
                        .filter(|name| !name.is_empty()),
                    conversation_id: row.try_get("conversation_id")?,
                    conversation_title: row.try_get("conversation_title")?,
                    created_at: row.try_get("created_at")?,
                    manifest: row
                        .try_get::<Option<String>, _>("manifest_json")?
                        .map(|s| serde_json::from_str(&s))
                        .transpose()
                        .map_err(|e| AppError::Agent(e.to_string()))?,
                    sources: row
                        .try_get::<Option<String>, _>("sources_json")?
                        .map(|s| serde_json::from_str(&s))
                        .transpose()
                        .map_err(|e| AppError::Agent(e.to_string()))?,
                    knowledge_reads: row
                        .try_get::<Option<String>, _>("knowledge_reads_json")?
                        .map(|s| serde_json::from_str(&s))
                        .transpose()
                        .map_err(|e| AppError::Agent(e.to_string()))?,
                    skill_reads: row
                        .try_get::<Option<String>, _>("skill_reads_json")?
                        .map(|s| serde_json::from_str(&s))
                        .transpose()
                        .map_err(|e| AppError::Agent(e.to_string()))?,
                    run_id: row.try_get("run_id")?,
                    operation_id: row.try_get("operation_id")?,
                })
            })
            .collect()
    }

    /// Lists something the bots made as a Result of the Space. A path must name an existing
    /// entry; a URL must be http(s).
    #[cfg(test)]
    pub(crate) async fn save_result(&self, id: &str, input: NewResult) -> Result<SpaceResult> {
        let (_, folder) = self.space_and_folder(id).await?;
        let title = input.title.trim();
        if title.is_empty() {
            return Err(AppError::Validation("a Result needs a title".into()));
        }
        if title.chars().count() > 200 || input.summary.chars().count() > 4000 {
            return Err(AppError::Validation(
                "a Result's title is at most 200 characters and its summary 4000".into(),
            ));
        }
        let path = match input
            .path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            Some(raw) => {
                let path = files::clean_path(raw)?;
                if !self.item_exists(id, &folder, &path).await? {
                    return Err(AppError::NotFound(format!("no `{path}` in this Space")));
                }
                Some(path)
            }
            None => None,
        };
        let url = input
            .url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty());
        if let Some(url) = url {
            let parsed = url::Url::parse(url).ok();
            let web = parsed
                .as_ref()
                .is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some());
            if !web || url.len() > 2048 {
                return Err(AppError::Validation(
                    "a Result link must be an http(s) URL of at most 2048 characters".into(),
                ));
            }
        }
        if path.is_none() && url.is_none() {
            return Err(AppError::Validation(
                "a Result needs a path or a url".into(),
            ));
        }
        let result_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO space_results (id, space_id, title, path, url, summary, bot_id, \
             conversation_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .bind(&result_id)
        .bind(id)
        .bind(title)
        .bind(&path)
        .bind(url)
        .bind(input.summary.trim())
        .bind(&input.bot_id)
        .bind(&input.conversation_id)
        .bind(now_iso())
        .execute(self.pool.as_ref())
        .await?;
        self.results(id)
            .await?
            .into_iter()
            .find(|result| result.id == result_id)
            .ok_or_else(|| AppError::Agent("the Result was not saved".into()))
    }

    /// Publish an immutable group of files and the run's observed source revisions atomically.
    pub(crate) async fn publish_result(
        &self,
        id: &str,
        input: NewResult,
        paths: Vec<String>,
        operation_id: &str,
        run_id: Option<&str>,
        evidence: rushdino_agent::RunEvidence,
    ) -> Result<SpaceResult> {
        use sha2::{Digest, Sha256};
        use tokio::io::AsyncReadExt;

        if operation_id.trim().is_empty()
            || operation_id.len() > 200
            || (paths.is_empty() && input.url.is_none())
            || paths.len() > 100
        {
            return Err(AppError::Validation(
                "a Result needs an operation ID and a URL or up to 100 files".into(),
            ));
        }
        if input.title.trim().is_empty()
            || input.title.chars().count() > 200
            || input.summary.chars().count() > 4000
        {
            return Err(AppError::Validation(
                "invalid Result title or summary".into(),
            ));
        }
        if let Some(url) = &input.url {
            if url.len() > 2048
                || !url::Url::parse(url)
                    .ok()
                    .is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
            {
                return Err(AppError::Validation(
                    "a Result link must be an http(s) URL of at most 2048 characters".into(),
                ));
            }
        }
        let conversation = input
            .conversation_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::Validation("a snapshot requires a conversation".into()))?;
        let mut paths = paths
            .into_iter()
            .map(|p| files::clean_path(&p))
            .collect::<Result<Vec<_>>>()?;
        for path in &paths {
            self.server_path(id, path).await?;
        }
        paths.sort();
        if paths.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(AppError::Validation("duplicate Result path".into()));
        }
        // Check a committed receipt before touching the working folder: a disconnected client
        // can recover its delivery even if the files or linked folder have since moved.
        let request_hash = hex::encode(Sha256::digest(
            serde_json::to_vec(&(
                id,
                input.title.trim(),
                input.summary.trim(),
                &input.path,
                &input.url,
                &input.bot_id,
                conversation,
                &paths,
            ))
            .map_err(|e| AppError::Agent(e.to_string()))?,
        ));
        if let Some(row) = sqlx::query(
            "SELECT result_id, request_hash FROM context_result_receipts WHERE operation_id = ?",
        )
        .bind(operation_id)
        .fetch_optional(self.pool.as_ref())
        .await?
        {
            let old_hash: String = row.try_get("request_hash")?;
            let result_id: String = row.try_get("result_id")?;
            if old_hash != request_hash {
                return Err(AppError::Conflict(
                    "operation ID reused with different Result".into(),
                ));
            }
            return self
                .matching_results(id, Some(conversation), Some(&result_id))
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| AppError::NotFound("Result".into()));
        }
        let folder = if paths.is_empty() {
            None
        } else {
            Some(self.space_and_folder(id).await?.1)
        };
        let primary_path = input.path.clone().or_else(|| paths.first().cloned());
        // The staged bytes are temporary disk files; only chunks are held in memory.
        let staged = if let Some(folder) = folder {
            files::stage_snapshot(&folder, paths, crate::context_hub::SOURCE_MAX).await?
        } else {
            Vec::new()
        };
        let mut connection = self.pool.acquire().await?;
        let publication: Result<String> = async {
            let mut tx = sqlx::Connection::begin_with(&mut *connection, "BEGIN IMMEDIATE").await?;
            if let Some(row) = sqlx::query(
                "SELECT result_id, request_hash FROM context_result_receipts WHERE operation_id = ?",
            )
            .bind(operation_id)
            .fetch_optional(&mut *tx)
            .await?
            {
                let old_hash: String = row.try_get("request_hash")?;
                let result_id: String = row.try_get("result_id")?;
                if old_hash != request_hash {
                    return Err(AppError::Conflict(
                        "operation ID reused with different Result".into(),
                    ));
                }
                tx.commit().await?;
                return Ok(result_id);
            }
            let result_id = Uuid::new_v4().to_string();
            let mut manifest = Vec::new();
            for (path, temp, digest, size) in staged {
                let mut temp = tokio::fs::File::from_std(temp);
                let source_id = hex::encode(Sha256::digest(Uuid::new_v4().as_bytes()));
                let name = Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| AppError::Validation("invalid filename".into()))?;
                sqlx::query("INSERT INTO context_hub_sources (id, conversation_id, name, size, sha256, written, ready, updated_at) VALUES (?, ?, ?, ?, ?, ?, 1, unixepoch())")
                    .bind(&source_id).bind(conversation).bind(name).bind(size as i64).bind(&digest).bind(size as i64).execute(&mut *tx).await?;
                let mut offset = 0u64;
                let mut chunk = vec![0; crate::context_hub::PIECE_MAX];
                while offset < size {
                    let length = ((size - offset) as usize).min(chunk.len());
                    temp.read_exact(&mut chunk[..length]).await?;
                    sqlx::query(
                        "INSERT INTO context_hub_pieces (source_id, offset, bytes) VALUES (?, ?, ?)",
                    )
                    .bind(&source_id)
                    .bind(offset as i64)
                    .bind(&chunk[..length])
                    .execute(&mut *tx)
                    .await?;
                    offset += length as u64;
                }
                manifest.push(ResultFile {
                    path,
                    source_id,
                    sha256: digest,
                    size,
                });
            }
            sqlx::query("INSERT INTO space_results (id, space_id, title, path, url, summary, bot_id, conversation_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&result_id).bind(id).bind(input.title.trim()).bind(&primary_path).bind(&input.url).bind(input.summary.trim()).bind(&input.bot_id).bind(conversation).bind(now_iso()).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO context_result_receipts (result_id, operation_id, request_hash, run_id, manifest_json, sources_json, knowledge_reads_json, skill_reads_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&result_id).bind(operation_id).bind(request_hash).bind(run_id)
                .bind(serde_json::to_string(&manifest).map_err(|e| AppError::Agent(e.to_string()))?)
                .bind(serde_json::to_string(&evidence.sources).map_err(|e| AppError::Agent(e.to_string()))?)
                .bind(serde_json::to_string(&evidence.knowledge_reads).map_err(|e| AppError::Agent(e.to_string()))?)
                .bind(serde_json::to_string(&evidence.skill_reads).map_err(|e| AppError::Agent(e.to_string()))?).execute(&mut *tx).await?;
            tx.commit().await?;
            Ok(result_id)
        }
        .await;
        // SQLite may implicitly roll back on SQLITE_FULL or IOERR. Discard the
        // handle on database errors so the driver's stale savepoint depth cannot poison retries.
        if matches!(&publication, Err(AppError::Db(_))) {
            connection.close_on_drop();
        }
        drop(connection);
        let result_id = publication?;
        self.matching_results(id, Some(conversation), Some(&result_id))
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| AppError::Agent("the Result was not saved".into()))
    }

    /// Who is working on the Space's files now: Main's running turn on a file's chat, and every
    /// teammate holding a team post on a file's mission.
    pub(crate) async fn presence(
        &self,
        runtime: &rushdino_agent::AgentRuntime,
        id: &str,
    ) -> Result<Vec<Presence>> {
        self.get(id).await?;
        let rows = sqlx::query(&format!(
            "SELECT {FILE_COLUMNS} FROM space_files WHERE space_id = ?1"
        ))
        .bind(id)
        .fetch_all(self.pool.as_ref())
        .await?;
        let files: Vec<SpaceFile> = rows.iter().map(map_file).collect::<Result<_>>()?;
        let runs = super::active_runs(runtime, None).await;
        let mut presence = Vec::new();
        for file in &files {
            presence.extend(self.working_in(&runs, file).await?);
        }
        for entry in &mut presence {
            entry.bot_name = sqlx::query_scalar("SELECT display_name FROM bots WHERE id = ?1")
                .bind(&entry.bot_id)
                .fetch_optional(self.pool.as_ref())
                .await?
                .filter(|name: &String| !name.is_empty());
        }
        Ok(presence)
    }

    /// Who works on one opened file now: Main's running turn on its chat, and every teammate
    /// holding a team post on its mission. `runs` are the active runs by conversation.
    async fn working_in(
        &self,
        runs: &std::collections::HashMap<String, (String, String)>,
        file: &SpaceFile,
    ) -> Result<Vec<Presence>> {
        let mut presence = Vec::new();
        if let Some((run_id, _)) = runs.get(&file.conversation_id) {
            presence.push(Presence {
                bot_id: rushdino_common::bot_identity::main_id(&self.pool).await?,
                bot_name: None,
                path: file.path.clone(),
                conversation_id: file.conversation_id.clone(),
                state: "running".into(),
                run_id: Some(run_id.clone()),
            });
        }
        let posts: Vec<(String, String)> = sqlx::query_as(
            "SELECT DISTINCT to_agent, state FROM agent_messages \
             WHERE mission_id = ?1 AND state IN ('pending', 'processing')",
        )
        .bind(&file.mission_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        for (bot, state) in posts {
            presence.push(Presence {
                bot_id: bot,
                bot_name: None,
                path: file.path.clone(),
                conversation_id: file.conversation_id.clone(),
                state,
                run_id: None,
            });
        }
        Ok(presence)
    }

    /// Each bot's cursor in an opened file, from its recent tool calls on the file's mission
    /// (`activity`, the engine's log); a file never opened has none.
    pub(crate) async fn cursors(
        &self,
        runtime: &rushdino_agent::AgentRuntime,
        activity: Option<&rushdino_agent::tool_activity::ToolActivityLog>,
        id: &str,
        raw_path: &str,
    ) -> Result<Vec<super::cursors::FileCursor>> {
        let space = self.get(id).await?;
        let path = files::clean_path(raw_path)?;
        let path = kinds::canvas_root(&path).unwrap_or(path);
        let Some(file) = find_file(self.pool.as_ref(), id, &path).await? else {
            return Ok(Vec::new());
        };
        let runs = super::active_runs(runtime, Some(&file.conversation_id)).await;
        let mut working: Vec<String> = self
            .working_in(&runs, &file)
            .await?
            .into_iter()
            .map(|p| p.bot_id)
            .collect();
        working.sort();
        working.dedup();
        let calls = activity
            .map(|log| log.for_mission(&file.mission_id))
            .unwrap_or_default();
        Ok(super::cursors::file_cursors(
            Path::new(&space.path),
            &space.id,
            &file.path,
            calls,
            &working,
            chrono::Utc::now(),
        ))
    }
}

/// The header every message on a file starts with, so "this" means what the operator sees.
pub(crate) fn file_prompt(
    space: &Space,
    folder: &Path,
    file: &SpaceFile,
    selection: Option<&str>,
    message: &str,
) -> String {
    // Every value stays on the header line and inside its own field.
    let clean = |value: &str| value.replace(['|', ']', '\n', '\r'], " ");
    let selection = selection
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(clean)
        .unwrap_or_else(|| "(none)".to_owned());
    format!(
        "[Space: {name} ({id}) | Folder: {folder} | File: {path} | Kind: {kind} | Selection: {selection} | Mission: {mission} | Board label: {label}]\n\n{message}",
        name = clean(&space.name),
        id = space.id,
        folder = clean(&folder.to_string_lossy()),
        path = clean(&file.path),
        kind = file.kind.as_str(),
        mission = file.mission_id,
        label = file.board_label(),
    )
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "result_tests.rs"]
mod result_tests;
