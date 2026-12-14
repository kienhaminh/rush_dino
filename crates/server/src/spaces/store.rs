//! My Space stores a desktop catalog, file chats, Results and presence.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_agent::{AgentMessage, AgentMessageStore, BotTask, BotTaskStore};
use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

use super::files;
use super::kinds::{self, FileKind};
use super::now_iso;
use super::turns::{require_turn_message, submit_or_steer_turn, FileTurn};
use crate::run_operations::SteeringInput;
use crate::runtime_state::RuntimeState;

pub(crate) const PERSONAL_SPACE_ID: &str = "00000000-0000-4000-8000-000000000001";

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
    #[schemars(skip)]
    pub steering: Option<SteeringInput>,
}

pub(crate) fn require_personal(id: &str) -> Result<()> {
    if id != PERSONAL_SPACE_ID {
        return Err(AppError::NotFound("Space".into()));
    }
    Ok(())
}

fn local_path(raw: &str) -> Result<String> {
    let path = files::clean_path(raw)?;
    if !path.starts_with("@local/") {
        return Err(AppError::Validation(
            "My Space requires a desktop @local/ path".into(),
        ));
    }
    Ok(path)
}

fn desktop_only() -> AppError {
    AppError::Validation("My Space files are available only on the desktop".into())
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

const FILE_COLUMNS: &str =
    "id, space_id, path, conversation_id, mission_id, created_at, updated_at";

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

#[derive(Clone)]
pub(crate) struct SpaceStore {
    pool: Arc<SqlitePool>,
}

impl SpaceStore {
    pub(crate) fn new(pool: Arc<SqlitePool>, _data_dir: PathBuf) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub(crate) async fn list(&self) -> Result<Vec<Space>> {
        Ok(vec![self.personal().await?])
    }

    pub(crate) async fn get(&self, id: &str) -> Result<Space> {
        require_personal(id)?;
        self.personal().await
    }

    /// The legacy schema requires a unique path. Use a logical marker for new rows,
    /// and never fetch, rewrite or expose the path of a pre-existing personal row.
    pub(crate) async fn personal(&self) -> Result<Space> {
        let select = "SELECT created_at, updated_at FROM spaces WHERE id = ?";
        let row = match sqlx::query(select)
            .bind(PERSONAL_SPACE_ID)
            .fetch_optional(self.pool())
            .await?
        {
            Some(row) => row,
            None => {
                sqlx::query("INSERT INTO spaces (id,name,path) VALUES (?, 'My Space', '@local') ON CONFLICT(id) DO NOTHING")
                    .bind(PERSONAL_SPACE_ID).execute(self.pool()).await?;
                sqlx::query(select)
                    .bind(PERSONAL_SPACE_ID)
                    .fetch_one(self.pool())
                    .await?
            }
        };
        Ok(Space {
            id: PERSONAL_SPACE_ID.into(),
            name: "My Space".into(),
            path: String::new(),
            managed: false,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }

    pub(crate) async fn tree(&self, id: &str) -> Result<Value> {
        let space = self.get(id).await?;
        let mut entries = Vec::new();
        super::hybrid::append_tree(self.pool(), id, &mut entries).await?;
        Ok(json!({"space":space,"entries":entries,"truncated":false}))
    }

    // Knowledge and bundle callers must fail closed until they support desktop files.
    pub(crate) async fn read(&self, _id: &str, _path: &str) -> Result<Value> {
        Err(desktop_only())
    }

    pub(crate) async fn write_cas(
        &self,
        _id: &str,
        _path: &str,
        _content: String,
        _expected_revision: Option<&str>,
        _editor: &str,
    ) -> Result<((), String)> {
        Err(desktop_only())
    }

    pub(crate) async fn open_raw(&self, _id: &str, _path: &str) -> Result<(std::fs::File, u64)> {
        Err(desktop_only())
    }

    pub(crate) async fn id_for_folder(&self, _folder: &Path) -> Result<String> {
        Err(AppError::forbidden(
            "outside_turn_space",
            "server folders cannot access My Space",
        ))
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
        let path = local_path(raw_path)?;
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
        let pending_check =
            super::local_jobs::pending(&self.pool, &file.space_id, Some(&file.path)).await?;
        Ok(FileDetail {
            pending_check,
            file,
            tasks,
            team_messages,
            active_run,
        })
    }

    async fn open_row(&self, id: &str, raw_path: &str) -> Result<SpaceFile> {
        let space = self.get(id).await?;
        let path = local_path(raw_path)?;
        // A file inside a canvas shares the canvas's chat.
        let path = kinds::canvas_root(&path).unwrap_or(path);
        if !super::hybrid::exists(self.pool(), id, &path).await? {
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
        let space = self.get(id).await?;
        ensure_local_mission(self.pool(), &file.mission_id).await?;
        let prompt = file_prompt(&space, &file, message);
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
             WHERE r.space_id = ?1 AND (r.path IS NULL OR r.path GLOB '@local/*') AND (?2 IS NULL OR r.conversation_id = ?2) \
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

    /// Record a reference to one desktop item or a URL without copying file bytes.
    pub(crate) async fn publish_result(
        &self,
        id: &str,
        input: NewResult,
        operation_id: &str,
        run_id: Option<&str>,
        evidence: rushdino_agent::RunEvidence,
    ) -> Result<SpaceResult> {
        use sha2::{Digest, Sha256};
        self.get(id).await?;

        if operation_id.trim().is_empty()
            || operation_id.len() > 200
            || (input.path.is_none() == input.url.is_none())
        {
            return Err(AppError::Validation(
                "a Result needs an operation ID and a URL or one desktop file".into(),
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
            .ok_or_else(|| AppError::Validation("a Result requires a conversation".into()))?;
        let primary_path = input.path.as_deref().map(local_path).transpose()?;
        // Retain the legacy receipt hash shape so URL retries still resolve.
        let request_hash = hex::encode(Sha256::digest(
            serde_json::to_vec(&(
                id,
                input.title.trim(),
                input.summary.trim(),
                &input.path,
                &input.url,
                &input.bot_id,
                conversation,
                primary_path.as_slice(),
            ))
            .map_err(|e| AppError::Agent(e.to_string()))?,
        ));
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
            // Check after idempotency lookup under the same write lock as catalog sync.
            if let Some(path) = &primary_path {
                let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=? AND path=? AND active=1)")
                    .bind(id).bind(path).fetch_one(&mut *tx).await?;
                if !exists {
                    return Err(AppError::NotFound("Desktop item".into()));
                }
            }
            let result_id = Uuid::new_v4().to_string();
            sqlx::query("INSERT INTO space_results (id, space_id, title, path, url, summary, bot_id, conversation_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&result_id).bind(id).bind(input.title.trim()).bind(primary_path).bind(&input.url).bind(input.summary.trim()).bind(&input.bot_id).bind(conversation).bind(now_iso()).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO context_result_receipts (result_id, operation_id, request_hash, run_id, manifest_json, sources_json, knowledge_reads_json, skill_reads_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&result_id).bind(operation_id).bind(request_hash).bind(run_id)
                .bind("[]")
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
            "SELECT {FILE_COLUMNS} FROM space_files WHERE space_id = ?1 AND path GLOB '@local/*'"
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
        let path = local_path(raw_path)?;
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

/// Never resume a legacy server-folder mission, including a retired one.
async fn ensure_local_mission(pool: &SqlitePool, mission: &str) -> Result<()> {
    let pinned: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mission_folders WHERE mission_id=?)")
            .bind(mission)
            .fetch_one(pool)
            .await?;
    if pinned {
        return Err(AppError::forbidden(
            "legacy_space_mission",
            "This chat is pinned to a previous server folder",
        ));
    }
    Ok(())
}

fn file_prompt(space: &Space, file: &SpaceFile, message: &str) -> String {
    let path = file.path.replace(['|', ']', '\n', '\r'], " ");
    format!(
        "[Space: My Space ({id}) | File: {path} | Kind: {kind} | Mission: {mission} | Board label: {label}]\nUse the space tool for this local artifact and confirm completion on the desktop.\n\n{message}",
        path = path,
        message = message,
        id = space.id,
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
