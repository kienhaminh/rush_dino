//! My Space stores a desktop catalog, file chats and presence.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_agent::groups::{working_areas, Groups, PostMessage};
use rushdino_agent::team_hierarchy::OPERATOR;
use rushdino_common::{models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

use super::files;
use super::kinds::{self, FileKind};
use super::now_iso;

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

/// An opened file, its mission and its team chat.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceFile {
    pub id: String,
    pub space_id: String,
    pub path: String,
    pub kind: FileKind,
    /// Its chat with Main from before every bot answered there.
    pub conversation_id: String,
    pub mission_id: String,
    /// The group chat its team works in. None when it was never opened, or is pinned to a
    /// server folder.
    pub group_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// An opened file: its team chat is the group in `file`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_check: Option<Value>,
    pub file: SpaceFile,
}

/// A bot working on one of the Space's files right now.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    pub bot_id: String,
    pub bot_name: Option<String>,
    pub path: String,
    pub conversation_id: String,
    /// `processing`, or `pending` while its turn waits.
    pub state: String,
}

/// A message to the team of one file of a Space.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileMessageRequest {
    pub path: String,
    pub message: String,
    /// The message of the file's chat it answers.
    pub parent_id: Option<String>,
    pub request_id: Option<String>,
}

pub(crate) fn require_personal(id: &str) -> Result<()> {
    if id != PERSONAL_SPACE_ID {
        return Err(AppError::NotFound("Space".into()));
    }
    Ok(())
}

fn require_turn_message(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("message is required".into()));
    }
    Ok(trimmed)
}

fn local_path(raw: &str) -> Result<String> {
    files::clean_path(raw)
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
        group_id: row.try_get("group_id")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

const FILE_COLUMNS: &str =
    "id, space_id, path, conversation_id, mission_id, group_id, created_at, updated_at";

async fn find_file(pool: &SqlitePool, space_id: &str, path: &str) -> Result<Option<SpaceFile>> {
    let row = sqlx::query(&format!(
        "SELECT {FILE_COLUMNS} FROM space_files \
         WHERE space_id = ?1 AND path = ?2 \
           AND archived_at IS NULL AND path NOT LIKE '.rushdino-archived/%'"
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

pub(crate) async fn ensure_personal_row(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "INSERT INTO spaces (id, name, path) VALUES (?1, 'My Space', '') \
         ON CONFLICT DO NOTHING",
    )
    .bind(PERSONAL_SPACE_ID)
    .execute(pool)
    .await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spaces WHERE id = ?1)")
        .bind(PERSONAL_SPACE_ID)
        .fetch_one(pool)
        .await?;
    if !exists {
        // Another row already occupies `path = ''` (UNIQUE constraint).
        let sentinel = format!("rushdino-personal:{PERSONAL_SPACE_ID}");
        sqlx::query(
            "INSERT INTO spaces (id, name, path) VALUES (?1, 'My Space', ?2) \
             ON CONFLICT(id) DO NOTHING",
        )
        .bind(PERSONAL_SPACE_ID)
        .bind(sentinel)
        .execute(pool)
        .await?;
    }
    Ok(())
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
                ensure_personal_row(self.pool()).await?;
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
        let truncated = super::hybrid::append_tree(self.pool(), id, &mut entries).await?;
        Ok(json!({"space":space,"entries":entries,"truncated":truncated}))
    }

    /// Opens a file, making its team chat the first time.
    pub(crate) async fn open(
        &self,
        groups: &Groups,
        id: &str,
        raw_path: &str,
    ) -> Result<FileDetail> {
        let mut file = self.open_row(id, raw_path).await?;
        if ensure_local_mission(self.pool(), &file.mission_id)
            .await
            .is_ok()
        {
            file.group_id = Some(self.chat_of(groups, &file).await?);
        }
        self.detail_of(file).await
    }

    /// A file window's state, for a file that was opened before.
    pub(crate) async fn detail(&self, id: &str, raw_path: &str) -> Result<FileDetail> {
        self.get(id).await?;
        let path = local_path(raw_path)?;
        let path = kinds::canvas_root(&path).unwrap_or(path);
        let file = find_file(self.pool.as_ref(), id, &path)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("`{path}` has not been opened yet")))?;
        self.detail_of(file).await
    }

    async fn detail_of(&self, file: SpaceFile) -> Result<FileDetail> {
        let pending_check =
            super::local_jobs::pending(&self.pool, &file.space_id, Some(&file.path)).await?;
        Ok(FileDetail {
            pending_check,
            file,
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
        let inserted = sqlx::query(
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
        if inserted.rows_affected() == 0 {
            let _ = sqlx::query("DELETE FROM conversations WHERE id = ?1")
                .bind(&conversation.id)
                .execute(self.pool.as_ref())
                .await;
        }
        find_file(self.pool.as_ref(), &space.id, &path)
            .await?
            .ok_or_else(|| AppError::Agent(format!("file `{path}` could not be opened")))
    }

    pub(crate) async fn send_message(
        &self,
        groups: &Groups,
        id: &str,
        payload: FileMessageRequest,
    ) -> Result<Value> {
        if let Some(request_id) = &payload.request_id {
            if request_id.trim().is_empty() || request_id.len() > 256 {
                return Err(AppError::Validation("invalid requestId".into()));
            }
        }
        let message = require_turn_message(&payload.message)?;
        let mut file = self.open_row(id, &payload.path).await?;
        ensure_local_mission(self.pool(), &file.mission_id).await?;
        let group = self.chat_of(groups, &file).await?;
        file.group_id = Some(group.clone());
        let sent = groups
            .post(
                OPERATOR,
                &group,
                PostMessage {
                    body: message.to_owned(),
                    parent_id: payload.parent_id,
                    request_id: payload.request_id,
                    ..Default::default()
                },
            )
            .await?;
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
        file.updated_at = now;
        Ok(json!({ "file": file, "message": sent }))
    }

    /// The group every bot answers this file in. Its turns recall the Space's memory.
    async fn chat_of(&self, groups: &Groups, file: &SpaceFile) -> Result<String> {
        rushdino_agent::memory_scope::set_space_for_mission(
            self.pool(),
            &file.mission_id,
            Some(&file.space_id),
        )
        .await?;
        groups.for_file(&file.id).await
    }

    /// Who is working on the Space's files now.
    pub(crate) async fn presence(&self, id: &str) -> Result<Vec<Presence>> {
        self.get(id).await?;
        let rows = sqlx::query(&format!(
            "SELECT {FILE_COLUMNS} FROM space_files \
             WHERE space_id = ?1 AND archived_at IS NULL AND path NOT LIKE '.rushdino-archived/%'"
        ))
        .bind(id)
        .fetch_all(self.pool.as_ref())
        .await?;
        let files: Vec<SpaceFile> = rows.iter().map(map_file).collect::<Result<_>>()?;
        let mut presence = self.working_in(&files).await?;
        let mut bots: Vec<&str> = presence.iter().map(|entry| entry.bot_id.as_str()).collect();
        bots.sort_unstable();
        bots.dedup();
        if bots.is_empty() {
            return Ok(presence);
        }
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT id, display_name FROM bots WHERE display_name != '' AND id IN (",
        );
        let mut ids = query.separated(", ");
        for bot in bots {
            ids.push_bind(bot);
        }
        ids.push_unseparated(")");
        let names: HashMap<String, String> = query
            .build_query_as::<(String, String)>()
            .fetch_all(self.pool.as_ref())
            .await?
            .into_iter()
            .collect();
        for entry in &mut presence {
            entry.bot_name = names.get(&entry.bot_id).cloned();
        }
        Ok(presence)
    }

    /// Who works on each of these opened files now: every bot with a turn on its mission, once
    /// per file, as `processing` when any of its turns there runs.
    async fn working_in(&self, files: &[SpaceFile]) -> Result<Vec<Presence>> {
        let mut turns: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for batch in files.chunks(500) {
            let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "SELECT mission_id, to_agent, state FROM bot_messages \
                 WHERE state IN ('pending', 'processing') AND mission_id IN (",
            );
            let mut missions = query.separated(", ");
            for file in batch {
                missions.push_bind(file.mission_id.as_str());
            }
            missions.push_unseparated(") ORDER BY state DESC, to_agent");
            let rows: Vec<(String, String, String)> =
                query.build_query_as().fetch_all(self.pool.as_ref()).await?;
            for (mission, bot, state) in rows {
                let working = turns.entry(mission).or_default();
                if !working.iter().any(|(other, _)| *other == bot) {
                    working.push((bot, state));
                }
            }
        }
        Ok(files
            .iter()
            .flat_map(|file| {
                turns
                    .get(&file.mission_id)
                    .into_iter()
                    .flatten()
                    .map(|(bot, state)| Presence {
                        bot_id: bot.clone(),
                        bot_name: None,
                        path: file.path.clone(),
                        conversation_id: file.conversation_id.clone(),
                        state: state.clone(),
                    })
            })
            .collect())
    }

    /// Each bot's cursor in an opened file, from its recent tool calls on the file's mission
    /// (`activity`, the engine's log); a file never opened has none.
    pub(crate) async fn cursors(
        &self,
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
        let mut working: Vec<String> = self
            .working_in(std::slice::from_ref(&file))
            .await?
            .into_iter()
            .map(|p| p.bot_id)
            .collect();
        working.sort();
        working.dedup();
        let calls = activity
            .map(|log| log.for_mission(&file.mission_id))
            .unwrap_or_default();
        let areas = match &file.group_id {
            Some(group) => working_areas(self.pool.as_ref(), group).await?,
            None => HashMap::new(),
        };
        Ok(super::cursors::file_cursors(
            Path::new(&space.path),
            &space.id,
            &file.path,
            calls,
            &working,
            &areas,
            chrono::Utc::now(),
        ))
    }
}

/// Never resume a legacy server-folder mission, including a retired one.
async fn ensure_local_mission(pool: &SqlitePool, mission: &str) -> Result<()> {
    let pinned: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM space_bindings WHERE mission_id=?)")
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

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
