//! Server side of the Studio bridge (ADR 0035): the Studio's own storage, its
//! sessions and the state the app publishes for agents. Every call names the
//! revision the frame runs; only a ready revision with the permission passes.
use std::path::PathBuf;

use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use sqlx::{sqlite::SqliteRow, Row};
use tokio::sync::Mutex;
use uuid::Uuid;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{
    manifest::{Manifest, ProjectFiles},
    not_found, permissions, validate_id, StudioStore,
};

pub const MAX_STORAGE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_STORAGE_VALUE_BYTES: usize = 512 * 1024;
pub const MAX_STATE_BYTES: usize = 16 * 1024;
const MAX_KEY_LEN: usize = 128;
/// `conversations.source` of a Studio session.
pub const STUDIO_SESSION_SOURCE: &str = "studio";
pub const PERMISSION_MISSING: &str = "studio_permission_missing";

/// Serializes storage writes so the size cap holds across concurrent calls.
static STORAGE_WRITES: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bridge {
    Storage,
    Agent,
    ProjectFiles(ProjectFiles),
}

impl Bridge {
    fn name(self) -> &'static str {
        match self {
            Self::Storage => "storage",
            Self::Agent => "agent",
            Self::ProjectFiles(ProjectFiles::Read) => "projectFiles read",
            Self::ProjectFiles(ProjectFiles::ReadWrite) => "projectFiles readwrite",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEntry {
    pub key: String,
    pub bytes: u64,
}

/// The conversation of one Studio and Project pair, or of a Studio bound to
/// no Project.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioSession {
    pub conversation_id: String,
    pub studio_id: String,
    pub project_id: Option<String>,
    pub state: Option<Value>,
    pub state_revision: Option<i64>,
    pub state_updated_at: Option<String>,
}

fn session(row: &SqliteRow) -> Result<StudioSession> {
    let state: Option<String> = row.try_get("state_json")?;
    Ok(StudioSession {
        conversation_id: row.try_get("conversation_id")?,
        studio_id: row.try_get("studio_id")?,
        project_id: row.try_get("project_id")?,
        state: state
            .map(|json| serde_json::from_str(&json))
            .transpose()
            .map_err(|e| AppError::Agent(format!("stored studio state is invalid: {e}")))?,
        state_revision: row.try_get("state_revision")?,
        state_updated_at: row.try_get("state_updated_at")?,
    })
}

const SESSION_COLUMNS: &str =
    "conversation_id, studio_id, project_id, state_json, state_revision, state_updated_at";

/// A storage key: one segment of letters, digits, `.`, `_` and `-`, not
/// hidden.
fn validate_key(key: &str) -> Result<()> {
    let valid = !key.is_empty()
        && key.len() <= MAX_KEY_LEN
        && !key.starts_with('.')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "storage key {key:?} must be 1 to {MAX_KEY_LEN} letters, digits, '.', '_' or '-', \
             not starting with '.'"
        )))
    }
}

fn encoded(value: &Value, limit: usize, what: &str) -> Result<String> {
    let json = serde_json::to_string(value).map_err(|e| AppError::Validation(e.to_string()))?;
    if json.len() > limit {
        return Err(AppError::Validation(format!(
            "{what} is larger than {limit} bytes"
        )));
    }
    Ok(json)
}

impl StudioStore {
    fn data_dir(&self, id: &str) -> PathBuf {
        self.studio_dir(id).join("data")
    }

    /// Refuses unless `revision` is ready and asks for `bridge`.
    pub async fn require_permission(&self, id: &str, revision: i64, bridge: Bridge) -> Result<()> {
        validate_id(id)?;
        let json: String = sqlx::query_scalar(
            "SELECT permissions_json FROM studio_revisions \
             WHERE studio_id = ? AND revision = ? AND status = 'ready'",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("studio {id} revision {revision}")))?;
        let granted = permissions(&json)?;
        let allowed = match bridge {
            Bridge::Storage => granted.storage,
            Bridge::Agent => granted.agent,
            Bridge::ProjectFiles(access) => granted.project_files >= Some(access),
        };
        if allowed {
            Ok(())
        } else {
            Err(AppError::Refused {
                kind: RefusalKind::Invalid,
                code: PERMISSION_MISSING,
                message: format!(
                    "studio {id} revision {revision} has no {} permission",
                    bridge.name()
                ),
            })
        }
    }

    pub async fn storage_get(&self, id: &str, revision: i64, key: &str) -> Result<Option<Value>> {
        self.require_permission(id, revision, Bridge::Storage)
            .await?;
        validate_key(key)?;
        match tokio::fs::read(self.data_dir(id).join(key)).await {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| AppError::Agent(format!("stored studio value {key} is invalid: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Writes `value` under `key`; `None` removes it.
    pub async fn storage_set(
        &self,
        id: &str,
        revision: i64,
        key: &str,
        value: Option<Value>,
    ) -> Result<()> {
        self.require_permission(id, revision, Bridge::Storage)
            .await?;
        validate_key(key)?;
        let dir = self.data_dir(id);
        let file = dir.join(key);
        let _guard = STORAGE_WRITES.lock().await;
        let Some(value) = value else {
            return match tokio::fs::remove_file(&file).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        };
        let json = encoded(&value, MAX_STORAGE_VALUE_BYTES, "a storage value")?;
        let used: u64 = self
            .storage_entries(id)
            .await?
            .iter()
            .filter(|entry| entry.key != key)
            .map(|entry| entry.bytes)
            .sum();
        if used + json.len() as u64 > MAX_STORAGE_BYTES as u64 {
            return Err(AppError::Validation(format!(
                "studio {id} storage would exceed {MAX_STORAGE_BYTES} bytes"
            )));
        }
        tokio::fs::create_dir_all(&dir).await?;
        let temp = dir.join(format!(".{key}.{}", Uuid::new_v4()));
        tokio::fs::write(&temp, json).await?;
        if let Err(e) = tokio::fs::rename(&temp, &file).await {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(e.into());
        }
        Ok(())
    }

    pub async fn storage_list(&self, id: &str, revision: i64) -> Result<Vec<StorageEntry>> {
        self.require_permission(id, revision, Bridge::Storage)
            .await?;
        self.storage_entries(id).await
    }

    async fn storage_entries(&self, id: &str) -> Result<Vec<StorageEntry>> {
        let mut entries = Vec::new();
        let mut dir = match tokio::fs::read_dir(self.data_dir(id)).await {
            Ok(dir) => dir,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(entries),
            Err(e) => return Err(e.into()),
        };
        while let Some(entry) = dir.next_entry().await? {
            let key = entry.file_name().to_string_lossy().into_owned();
            let metadata = entry.metadata().await?;
            if metadata.is_file() && validate_key(&key).is_ok() {
                entries.push(StorageEntry {
                    key,
                    bytes: metadata.len(),
                });
            }
        }
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(entries)
    }

    /// The session of this Studio and Project, created on first open.
    pub async fn open_session(&self, id: &str, project: Option<&str>) -> Result<StudioSession> {
        validate_id(id)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let name: String = sqlx::query_scalar("SELECT name FROM studios WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| not_found(id))?;
        if let Some(project) = project {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
                    .bind(project)
                    .fetch_one(&mut *tx)
                    .await?;
            if !exists {
                return Err(AppError::NotFound(format!("project {project}")));
            }
        }
        let existing = sqlx::query(&format!(
            "SELECT {SESSION_COLUMNS} FROM studio_sessions WHERE studio_id = ? AND project_id IS ?"
        ))
        .bind(id)
        .bind(project)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(row) = existing {
            return session(&row);
        }
        let conversation = format!("studio-{id}-{}", Uuid::new_v4());
        let at = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO conversations \
             (id, title, created_at, updated_at, kind, owner_id, source, project_id) \
             VALUES (?, ?, ?, ?, 'user', 'local', ?, ?)",
        )
        .bind(&conversation)
        .bind(&name)
        .bind(&at)
        .bind(&at)
        .bind(STUDIO_SESSION_SOURCE)
        .bind(project)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO studio_sessions (conversation_id, studio_id, project_id, created_at) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(&conversation)
        .bind(id)
        .bind(project)
        .bind(&at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(StudioSession {
            conversation_id: conversation,
            studio_id: id.to_owned(),
            project_id: project.map(str::to_owned),
            state: None,
            state_revision: None,
            state_updated_at: None,
        })
    }

    pub async fn session_by_conversation(
        &self,
        conversation: &str,
    ) -> Result<Option<StudioSession>> {
        sqlx::query(&format!(
            "SELECT {SESSION_COLUMNS} FROM studio_sessions WHERE conversation_id = ?"
        ))
        .bind(conversation)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(session)
        .transpose()
    }

    /// Replaces the state summary the app last published in `conversation`.
    pub async fn publish_state(
        &self,
        id: &str,
        conversation: &str,
        revision: i64,
        summary: Value,
    ) -> Result<()> {
        validate_id(id)?;
        let json = encoded(&summary, MAX_STATE_BYTES, "a Studio state summary")?;
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM studio_revisions \
             WHERE studio_id = ? AND revision = ? AND status = 'ready')",
        )
        .bind(id)
        .bind(revision)
        .fetch_one(&self.pool)
        .await?;
        if !ready {
            return Err(AppError::NotFound(format!(
                "studio {id} revision {revision}"
            )));
        }
        let updated = sqlx::query(
            "UPDATE studio_sessions SET state_json = ?, state_revision = ?, state_updated_at = ? \
             WHERE conversation_id = ? AND studio_id = ?",
        )
        .bind(json)
        .bind(revision)
        .bind(Utc::now().to_rfc3339())
        .bind(conversation)
        .bind(id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::NotFound(format!(
                "studio {id} session {conversation}"
            )));
        }
        Ok(())
    }

    /// The active revision and its manifest.
    pub async fn active_manifest(&self, id: &str) -> Result<(i64, Manifest)> {
        validate_id(id)?;
        let row = sqlx::query(
            "SELECT r.revision, r.manifest_json FROM studios s \
             JOIN studio_revisions r ON r.studio_id = s.id AND r.revision = s.active_revision \
             WHERE s.id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("studio {id} has no active revision")))?;
        let manifest = serde_json::from_str(&row.try_get::<String, _>("manifest_json")?)
            .map_err(|e| AppError::Agent(format!("stored studio manifest is invalid: {e}")))?;
        Ok((row.try_get("revision")?, manifest))
    }
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
