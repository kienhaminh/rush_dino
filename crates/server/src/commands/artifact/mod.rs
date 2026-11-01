//! Immutable task artifacts: content-addressed blobs under the runtime home
//! and one metadata row per owning task. Writes go temp file, fsync, rename,
//! then metadata; the sweep removes what an interruption left behind.
pub(super) mod commands;

use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::Utc;
use rushdino_common::{
    commands::{CommandError, CommandRequest, CommandResult, ErrorCode},
    config::CommandsConfig,
    AppConfig,
};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use tokio::sync::RwLock;

use super::{errors, redaction::Redactor, task::now, TaskBinding};

const COLUMNS: &str =
    "rowid, id, task_id, project_id, invocation_id, producer, sha256, size_bytes, \
     mime_type, encoding, display_name, redacted, state, created_at, expires_at";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encoding {
    Utf8,
    Base64,
}

impl Encoding {
    fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "utf8",
            Self::Base64 => "base64",
        }
    }
}

pub struct NewArtifact<'a> {
    pub task: &'a TaskBinding,
    pub invocation_id: &'a str,
    pub producer: &'a str,
    pub bytes: Vec<u8>,
    pub mime_type: &'a str,
    pub encoding: Encoding,
    pub display_name: Option<&'a str>,
}

pub struct Stored {
    pub row: Value,
    pub sha256: String,
    pub size: u64,
    pub encoding: String,
}

pub struct Page {
    pub items: Vec<Value>,
    pub last_rowid: Option<i64>,
    pub more: bool,
}

pub struct ArtifactStore {
    pool: Arc<SqlitePool>,
    root: PathBuf,
    limits: CommandsConfig,
    retention_days: u32,
    redactor: Redactor,
    /// Writers share it; the sweep takes it exclusively so it never races a
    /// blob that is renamed but not yet referenced.
    lock: RwLock<()>,
}

fn store_error(error: impl std::fmt::Display) -> CommandError {
    errors::store_error(
        error,
        "artifact store failed",
        "artifact storage is unavailable",
    )
}

pub(crate) fn not_found(id: &str) -> CommandError {
    errors::not_found(
        "no artifact with this id is visible to the task",
        "artifactId",
        id,
    )
}

fn metadata(row: &SqliteRow) -> Value {
    json!({
        "artifactId": row.get::<String, _>("id"),
        "sha256": row.get::<String, _>("sha256"),
        "sizeBytes": row.get::<i64, _>("size_bytes"),
        "mimeType": row.get::<String, _>("mime_type"),
        "encoding": row.get::<String, _>("encoding"),
        "displayName": row.get::<Option<String>, _>("display_name"),
        "redacted": row.get::<bool, _>("redacted"),
        "taskId": row.get::<String, _>("task_id"),
        "projectId": row.get::<String, _>("project_id"),
        "invocationId": row.get::<String, _>("invocation_id"),
        "producer": row.get::<String, _>("producer"),
        "createdAt": row.get::<String, _>("created_at"),
        "expiresAt": row.get::<String, _>("expires_at"),
    })
}

/// The reference a result lists in `artifacts`.
pub fn reference(artifact: &Value) -> Value {
    json!({
        "artifactId": artifact["artifactId"],
        "sha256": artifact["sha256"],
        "sizeBytes": artifact["sizeBytes"],
        "mimeType": artifact["mimeType"],
    })
}

impl ArtifactStore {
    pub fn new(pool: Arc<SqlitePool>, config: &AppConfig, secrets: Vec<String>) -> Self {
        Self {
            pool,
            root: config.data_dir.join("command-artifacts"),
            limits: config.commands.clone(),
            retention_days: config.tracing.retention_days,
            redactor: Redactor::new(secrets),
            lock: RwLock::new(()),
        }
    }

    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    pub fn inline_max(&self) -> usize {
        self.limits.inline_result_max_bytes.max(64)
    }

    /// Largest range one get returns; its base64 form fits the inline bound.
    pub fn range_max(&self) -> usize {
        self.inline_max() * 3 / 4
    }

    /// Produces the canonical bytes and redaction flag that `put` will use
    /// for an artifact of this MIME type. Callers can use the returned length
    /// when reporting original byte counts before artifact admission.
    pub fn redact_for_storage(&self, mime_type: &str, bytes: Vec<u8>) -> (Vec<u8>, bool) {
        if mime_type == "application/json" {
            match self.redactor.redact_json_bytes(&bytes) {
                Some(redacted) => redacted,
                None => self.redactor.redact_bytes(bytes),
            }
        } else {
            self.redactor.redact_bytes(bytes)
        }
    }

    fn blob(&self, sha256: &str) -> PathBuf {
        self.root.join("blobs").join(&sha256[..2]).join(sha256)
    }

    fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    pub async fn usage(&self, task_id: &str) -> Result<Value, CommandError> {
        Ok(json!({
            "storedBytes": self.stored_bytes(self.pool.as_ref(), task_id).await?,
            "limitBytes": self.limits.task_artifact_max_bytes,
            "artifactLimitBytes": self.limits.artifact_max_bytes,
        }))
    }

    async fn stored_bytes<'e, E: sqlx::SqliteExecutor<'e>>(
        &self,
        executor: E,
        task_id: &str,
    ) -> Result<i64, CommandError> {
        sqlx::query_scalar(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM command_artifacts \
             WHERE task_id = ? AND state = 'live'",
        )
        .bind(task_id)
        .fetch_one(executor)
        .await
        .map_err(store_error)
    }

    fn quota_error(&self, stored: i64, requested: u64) -> CommandError {
        CommandError::new(
            ErrorCode::LimitExceeded,
            "the task's live artifacts would exceed its storage limit",
        )
        .with_details(json!({
            "storedBytes": stored,
            "requestedBytes": requested,
            "limitBytes": self.limits.task_artifact_max_bytes,
        }))
    }

    pub async fn put(&self, new: NewArtifact<'_>) -> Result<Stored, CommandError> {
        self.put_inner(new, false).await
    }

    /// Stores code or structured input byte-for-byte. Heuristic pattern
    /// redaction can alter executable source or valid data, so this narrow
    /// path rejects known credentials and task tokens instead of rewriting
    /// content before it is persisted.
    pub async fn put_execution_input(&self, new: NewArtifact<'_>) -> Result<Stored, CommandError> {
        self.put_inner(new, true).await
    }

    async fn put_inner(
        &self,
        new: NewArtifact<'_>,
        exact_execution_input: bool,
    ) -> Result<Stored, CommandError> {
        let (bytes, mut redacted) = if exact_execution_input {
            (self.redactor.execution_input_bytes(new.bytes)?, false)
        } else {
            self.redact_for_storage(new.mime_type, new.bytes)
        };
        let display_name = new.display_name.map(|name| {
            let (name, changed) = self.redactor.redact_bytes(name.as_bytes().to_vec());
            redacted |= changed;
            String::from_utf8_lossy(&name).into_owned()
        });
        let size = bytes.len() as u64;
        if size > self.limits.artifact_max_bytes {
            return Err(CommandError::new(
                ErrorCode::PayloadTooLarge,
                "the artifact exceeds the per-artifact limit",
            )
            .with_details(
                json!({"sizeBytes": size, "limitBytes": self.limits.artifact_max_bytes}),
            ));
        }
        let stored = self
            .stored_bytes(self.pool.as_ref(), &new.task.task_id)
            .await?;
        if stored as u64 + size > self.limits.task_artifact_max_bytes {
            return Err(self.quota_error(stored, size));
        }
        let sha256 = rushdino_common::digest::sha256_hex(&bytes);
        let _writer = self.lock.read().await;
        let blob = self.blob(&sha256);
        let tmp = self.tmp();
        tokio::task::spawn_blocking(move || write_blob(&tmp, &blob, &bytes))
            .await
            .map_err(store_error)?
            .map_err(store_error)?;
        let id = format!("art_{}", uuid::Uuid::new_v4().simple());
        let created = now();
        let expires = rushdino_common::time::rfc3339_millis(
            Utc::now() + chrono::Duration::days(i64::from(self.retention_days)),
        );
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let stored = self.stored_bytes(&mut *tx, &new.task.task_id).await?;
        if stored as u64 + size > self.limits.task_artifact_max_bytes {
            return Err(self.quota_error(stored, size));
        }
        let row = sqlx::query(&format!(
            "INSERT INTO command_artifacts (id, task_id, project_id, invocation_id, producer, sha256, \
             size_bytes, mime_type, encoding, display_name, redacted, created_at, expires_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING {COLUMNS}"
        ))
        .bind(&id)
        .bind(&new.task.task_id)
        .bind(&new.task.project_id)
        .bind(new.invocation_id)
        .bind(new.producer)
        .bind(&sha256)
        .bind(size as i64)
        .bind(new.mime_type)
        .bind(new.encoding.label())
        .bind(display_name)
        .bind(redacted)
        .bind(&created)
        .bind(&expires)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)?;
        Ok(Stored {
            row: metadata(&row),
            sha256,
            size,
            encoding: new.encoding.label().to_owned(),
        })
    }

    /// A task's artifact row; other tasks' IDs are indistinguishable from
    /// missing ones, and only the owner learns that one expired.
    pub async fn owned(&self, task_id: &str, id: &str) -> Result<Stored, CommandError> {
        let row = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM command_artifacts WHERE id = ? AND task_id = ?"
        ))
        .bind(id)
        .bind(task_id)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(store_error)?
        .ok_or_else(|| not_found(id))?;
        if row.get::<String, _>("state") != "live" {
            return Err(CommandError::new(
                ErrorCode::Expired,
                "the artifact passed retention and its bytes were removed",
            )
            .with_details(json!({"artifactId": id})));
        }
        Ok(Stored {
            sha256: row.get("sha256"),
            size: row.get::<i64, _>("size_bytes") as u64,
            encoding: row.get("encoding"),
            row: metadata(&row),
        })
    }

    pub async fn read_range(
        &self,
        artifact: &Stored,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, CommandError> {
        let blob = self.blob(&artifact.sha256);
        let size = artifact.size;
        tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
            let mut file = std::fs::File::open(&blob)?;
            if file.metadata()?.len() != size {
                return Err(std::io::Error::other("artifact bytes changed size"));
            }
            file.seek(SeekFrom::Start(offset))?;
            let mut buf = vec![0; len];
            file.read_exact(&mut buf)?;
            Ok(buf)
        })
        .await
        .map_err(store_error)?
        .map_err(store_error)
    }

    pub async fn page(
        &self,
        task_id: &str,
        invocation_id: Option<&str>,
        after: i64,
        limit: usize,
    ) -> Result<Page, CommandError> {
        let rows = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM command_artifacts WHERE task_id = ? AND state = 'live' \
             AND (? IS NULL OR invocation_id = ?) AND rowid > ? ORDER BY rowid LIMIT ?"
        ))
        .bind(task_id)
        .bind(invocation_id)
        .bind(invocation_id)
        .bind(after)
        .bind(limit as i64 + 1)
        .fetch_all(self.pool.as_ref())
        .await
        .map_err(store_error)?;
        let budget = self.inline_max().saturating_sub(512);
        let mut page = Page {
            items: Vec::new(),
            last_rowid: None,
            more: false,
        };
        let mut used = 0;
        for (index, row) in rows.iter().enumerate() {
            let item = metadata(row);
            let cost = item.to_string().len() + 1;
            if index == limit || (!page.items.is_empty() && used + cost > budget) {
                page.more = true;
                break;
            }
            used += cost;
            page.items.push(item);
            page.last_rowid = Some(row.get("rowid"));
        }
        Ok(page)
    }

    /// Expires unpinned artifacts past retention and removes temporary files
    /// and blobs no live artifact references. At startup it also settles
    /// puts interrupted before their receipt.
    pub async fn sweep(&self, startup: bool) -> rushdino_common::Result<Value> {
        let _exclusive = self.lock.write().await;
        let now = now();
        let expired = sqlx::query(
            "UPDATE command_artifacts SET state = 'expired', expired_at = ? \
             WHERE state = 'live' AND expires_at <= ? AND NOT EXISTS (\
               SELECT 1 FROM command_artifact_pins p \
               WHERE p.artifact_id = command_artifacts.id AND p.released_at IS NULL)",
        )
        .bind(&now)
        .bind(&now)
        .execute(self.pool.as_ref())
        .await?
        .rows_affected();
        let live: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT sha256 FROM command_artifacts WHERE state = 'live'",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        let root = self.root.clone();
        let (temporary, blobs) = tokio::task::spawn_blocking(move || {
            let live: std::collections::HashSet<String> = live.into_iter().collect();
            remove_unreferenced(&root, &live)
        })
        .await
        .map_err(|error| rushdino_common::AppError::Agent(error.to_string()))??;
        let settled = if startup {
            self.settle_interrupted_puts().await?
        } else {
            0
        };
        Ok(json!({
            "expired": expired,
            "temporaryRemoved": temporary,
            "blobsRemoved": blobs,
            "interruptedPutsSettled": settled,
        }))
    }

    async fn settle_interrupted_puts(&self) -> rushdino_common::Result<usize> {
        let pending = sqlx::query(
            "SELECT task_id, request_id, invocation_id, contract_version FROM command_invocations \
             WHERE command_id = 'artifact.put' AND state = 'admitted'",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        for row in &pending {
            let invocation: String = row.get("invocation_id");
            let request = CommandRequest {
                protocol_version: rushdino_common::commands::PROTOCOL_VERSION,
                command_id: "artifact.put".to_owned(),
                contract_version: row.get::<i64, _>("contract_version") as u32,
                request_id: row.get("request_id"),
                arguments: json!({}),
                task_id: None,
            };
            let artifact = sqlx::query(&format!(
                "SELECT {COLUMNS} FROM command_artifacts WHERE invocation_id = ?"
            ))
            .bind(&invocation)
            .fetch_optional(self.pool.as_ref())
            .await?;
            let mut result = match artifact {
                Some(artifact) => {
                    let data = metadata(&artifact);
                    let mut result = CommandResult::succeeded(&request, data.clone());
                    result.artifacts = vec![reference(&data)];
                    result
                }
                None => CommandResult::failed(
                    Some(request.command_id.clone()),
                    Some(request.contract_version),
                    Some(request.request_id.clone()),
                    CommandError::new(
                        ErrorCode::ExecutionFailed,
                        "the put was interrupted before the artifact was stored",
                    )
                    .with_details(json!({"stored": false, "invocationId": invocation})),
                ),
            };
            result.invocation_id = Some(invocation);
            sqlx::query(
                "UPDATE command_invocations SET state = 'settled', result = ?, settled_at = ? \
                 WHERE task_id = ? AND request_id = ? AND state = 'admitted'",
            )
            .bind(serde_json::to_string(&result).unwrap_or_default())
            .bind(now())
            .bind(row.get::<String, _>("task_id"))
            .bind(row.get::<String, _>("request_id"))
            .execute(self.pool.as_ref())
            .await?;
        }
        Ok(pending.len())
    }
}

fn write_blob(tmp_dir: &Path, blob: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if blob.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(tmp_dir)?;
    let parent = blob.parent().expect("blob has a parent");
    std::fs::create_dir_all(parent)?;
    let tmp = tmp_dir.join(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        let mut permissions = file.metadata()?.permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&tmp, permissions)?;
        std::fs::rename(&tmp, blob)?;
        std::fs::File::open(parent)?.sync_all()
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

fn remove_unreferenced(
    root: &Path,
    live: &std::collections::HashSet<String>,
) -> rushdino_common::Result<(usize, usize)> {
    let mut temporary = 0;
    if let Ok(entries) = std::fs::read_dir(root.join("tmp")) {
        for entry in entries.flatten() {
            if std::fs::remove_file(entry.path()).is_ok() {
                temporary += 1;
            }
        }
    }
    let mut blobs = 0;
    let Ok(shards) = std::fs::read_dir(root.join("blobs")) else {
        return Ok((temporary, blobs));
    };
    for shard in shards.flatten() {
        let Ok(entries) = std::fs::read_dir(shard.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !live.contains(&name) && std::fs::remove_file(entry.path()).is_ok() {
                blobs += 1;
            }
        }
    }
    Ok((temporary, blobs))
}
