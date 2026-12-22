//! My Space stores a desktop catalog, file chats and presence.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_agent::{AgentMessage, AgentMessageStore, BotTask, BotTaskStore};
use rushdino_common::{chat_prompt, models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result};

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
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

const FILE_COLUMNS: &str =
    "id, space_id, path, conversation_id, mission_id, created_at, updated_at";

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
        let path = kinds::canvas_root(&path).unwrap_or(path);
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
        let mut file = self.open_row(id, &payload.path).await?;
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
            file.updated_at = now;
        }
        Ok(json!({ "file": file, "run": outcome.run }))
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
            "SELECT {FILE_COLUMNS} FROM space_files \
             WHERE space_id = ?1 AND archived_at IS NULL AND path NOT LIKE '.rushdino-archived/%'"
        ))
        .bind(id)
        .fetch_all(self.pool.as_ref())
        .await?;
        let files: Vec<SpaceFile> = rows.iter().map(map_file).collect::<Result<_>>()?;
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let runs = super::active_runs(runtime, None).await;
        let has_active_file_run = files.iter().any(|f| runs.contains_key(&f.conversation_id));
        let main = if has_active_file_run {
            Some(rushdino_common::bot_identity::main_id(&self.pool).await?)
        } else {
            None
        };

        // Batch-load active agent_messages for all active Space file missions (eliminates N+1).
        let mut posts_by_mission: std::collections::HashMap<String, Vec<(String, String)>> =
            std::collections::HashMap::new();
        let mut mission_ids: Vec<&str> = files.iter().map(|f| f.mission_id.as_str()).collect();
        mission_ids.sort_unstable();
        mission_ids.dedup();
        for batch in mission_ids.chunks(500) {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "SELECT mission_id, to_agent, state FROM agent_messages \
                 WHERE state IN ('pending', 'processing') AND mission_id IN (",
            );
            let mut sep = qb.separated(", ");
            for mission_id in batch {
                sep.push_bind(*mission_id);
            }
            sep.push_unseparated(") ORDER BY CASE state WHEN 'processing' THEN 0 ELSE 1 END");
            let post_rows = qb.build().fetch_all(self.pool.as_ref()).await?;
            for row in post_rows {
                let mission_id: String = row.try_get("mission_id")?;
                let to_agent: String = row.try_get("to_agent")?;
                let state: String = row.try_get("state")?;
                posts_by_mission
                    .entry(mission_id)
                    .or_default()
                    .push((to_agent, state));
            }
        }

        let mut presence = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for file in &files {
            if let (Some((run_id, state)), Some(main_id)) =
                (runs.get(&file.conversation_id), main.as_ref())
            {
                if seen.insert((main_id.clone(), file.path.clone())) {
                    presence.push(Presence {
                        bot_id: main_id.clone(),
                        bot_name: None,
                        path: file.path.clone(),
                        conversation_id: file.conversation_id.clone(),
                        state: state.clone(),
                        run_id: Some(run_id.clone()),
                    });
                }
            }
            if let Some(posts) = posts_by_mission.get(&file.mission_id) {
                for (bot, state) in posts {
                    if seen.insert((bot.clone(), file.path.clone())) {
                        presence.push(Presence {
                            bot_id: bot.clone(),
                            bot_name: None,
                            path: file.path.clone(),
                            conversation_id: file.conversation_id.clone(),
                            state: state.clone(),
                            run_id: None,
                        });
                    }
                }
            }
        }
        let mut bot_ids: Vec<&str> = presence.iter().map(|p| p.bot_id.as_str()).collect();
        bot_ids.sort_unstable();
        bot_ids.dedup();
        if !bot_ids.is_empty() {
            let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "SELECT id, display_name FROM bots WHERE id IN (",
            );
            let mut separated = query.separated(", ");
            for bot_id in &bot_ids {
                separated.push_bind(*bot_id);
            }
            separated.push_unseparated(")");
            let rows = query.build().fetch_all(self.pool.as_ref()).await?;
            let names: std::collections::HashMap<String, String> = rows
                .into_iter()
                .filter_map(|row| {
                    let id: String = row.try_get("id").ok()?;
                    let name: String = row.try_get("display_name").ok()?;
                    (!name.is_empty()).then_some((id, name))
                })
                .collect();
            for entry in &mut presence {
                entry.bot_name = names.get(&entry.bot_id).cloned();
            }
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
        let mut seen = std::collections::HashSet::new();
        if let Some((run_id, state)) = runs.get(&file.conversation_id) {
            let main = rushdino_common::bot_identity::main_id(&self.pool).await?;
            seen.insert(main.clone());
            presence.push(Presence {
                bot_id: main,
                bot_name: None,
                path: file.path.clone(),
                conversation_id: file.conversation_id.clone(),
                state: state.clone(),
                run_id: Some(run_id.clone()),
            });
        }
        let posts: Vec<(String, String)> = sqlx::query_as(
            "SELECT to_agent, state FROM agent_messages \
             WHERE mission_id = ?1 AND state IN ('pending', 'processing') \
             ORDER BY CASE state WHEN 'processing' THEN 0 ELSE 1 END",
        )
        .bind(&file.mission_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        for (bot, state) in posts {
            if seen.insert(bot.clone()) {
                presence.push(Presence {
                    bot_id: bot,
                    bot_name: None,
                    path: file.path.clone(),
                    conversation_id: file.conversation_id.clone(),
                    state,
                    run_id: None,
                });
            }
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
        chat_prompt!(space.file),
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
