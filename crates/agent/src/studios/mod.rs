//! Studios: sandboxed apps agents build and operators permit (ADR 0035).
//! SQLite owns revision status and the approved permission set; each
//! revision's bundle lives under `studios/<id>/revisions/<n>/` in the home.
pub mod actions;
pub mod bridge;
pub mod manifest;
pub mod project_files;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use chrono::Utc;
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use walkdir::WalkDir;

use rushdino_common::{digest::sha256_hex, AppError, Result};

pub use bridge::{Bridge, StorageEntry, StudioSession, STUDIO_SESSION_SOURCE};
use manifest::{validate_path, Manifest, Permissions, MANIFEST_FILE};

const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: usize = 1024 * 1024;
const MAX_BUNDLE_BYTES: usize = 4 * 1024 * 1024;
const LISTED_REVISIONS: i64 = 50;
/// The bridge SDK, served beside every ready revision; bundles cannot hold it.
pub const BRIDGE_FILE: &str = "rushdino-bridge.js";
const BRIDGE_SDK: &str = include_str!("bridge.js");

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioSummary {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub active_revision: Option<i64>,
    pub entry: Option<String>,
    pub latest_revision: i64,
    pub awaiting_approval: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionView {
    pub studio_id: String,
    pub revision: i64,
    pub status: String,
    pub active: bool,
    pub permissions: Permissions,
    pub file_count: i64,
    pub byte_size: i64,
    pub bundle_hash: String,
    pub author: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioDetail {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub active_revision: Option<i64>,
    pub entry: Option<String>,
    pub approved_permissions: Permissions,
    /// What the active revision asked for, which the bridge grants it.
    pub active_permissions: Option<Permissions>,
    /// Studio actions the active revision declares.
    pub actions: Vec<manifest::ActionSpec>,
    pub revisions: Vec<RevisionView>,
}

/// A file of a servable revision and the policy it must be served with.
pub struct StudioFile {
    pub bytes: Vec<u8>,
    pub content_security_policy: String,
}

/// The files of one revision, keyed by bundle path.
pub struct StudioBundle {
    pub revision: i64,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// A new revision: the latest revision's files, overlaid by `files` and
/// without `delete`.
pub struct Publish<'a> {
    pub studio: &'a str,
    pub files: BTreeMap<String, String>,
    pub delete: Vec<String>,
    pub author: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Reject,
}

impl Decision {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "approve" => Ok(Self::Approve),
            "reject" => Ok(Self::Reject),
            other => Err(AppError::Validation(format!(
                "decision must be approve or reject, not {other}"
            ))),
        }
    }
}

pub struct StudioStore {
    pool: SqlitePool,
    home: PathBuf,
}

const REVISION_COLUMNS: &str = "r.studio_id, r.revision, r.status, r.permissions_json, \
     r.file_count, r.byte_size, r.bundle_hash, r.author, r.decided_by, r.decided_at, \
     r.created_at, (s.active_revision IS r.revision) AS active";

fn now() -> String {
    Utc::now().to_rfc3339()
}

pub fn validate_id(id: &str) -> Result<()> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "studio id {id:?} must be lowercase letters, digits and dashes"
        )))
    }
}

fn permissions(json: &str) -> Result<Permissions> {
    serde_json::from_str(json)
        .map_err(|e| AppError::Agent(format!("stored studio permissions are invalid: {e}")))
}

fn revision_view(row: &SqliteRow) -> Result<RevisionView> {
    Ok(RevisionView {
        studio_id: row.try_get("studio_id")?,
        revision: row.try_get("revision")?,
        status: row.try_get("status")?,
        active: row.try_get("active")?,
        permissions: permissions(&row.try_get::<String, _>("permissions_json")?)?,
        file_count: row.try_get("file_count")?,
        byte_size: row.try_get("byte_size")?,
        bundle_hash: row.try_get("bundle_hash")?,
        author: row.try_get("author")?,
        decided_by: row.try_get("decided_by")?,
        decided_at: row.try_get("decided_at")?,
        created_at: row.try_get("created_at")?,
    })
}

fn not_found(id: &str) -> AppError {
    AppError::NotFound(format!("studio {id}"))
}

impl StudioStore {
    pub fn new(pool: SqlitePool, home: PathBuf) -> Self {
        Self { pool, home }
    }

    fn studios_root(&self) -> PathBuf {
        self.home.join("studios")
    }

    fn studio_dir(&self, id: &str) -> PathBuf {
        self.studios_root().join(id)
    }

    /// Where `delete` moves a Studio's files until its row is gone.
    fn deleted_dir(&self, id: &str) -> PathBuf {
        self.studios_root().join(format!(".deleted-{id}"))
    }

    /// Settles files left aside by a delete that stopped before its commit or
    /// its cleanup. The caller holds the write lock: a live Studio, whose row
    /// exists or whose delete has not committed, gets its files back if its
    /// directory is missing; otherwise they move to a trash directory
    /// that no later delete reuses. The caller removes the returned trash
    /// after releasing the lock.
    async fn settle_aside(&self, id: &str, live: bool) -> Result<Option<PathBuf>> {
        let aside = self.deleted_dir(id);
        if !aside.exists() {
            return Ok(None);
        }
        let dir = self.studio_dir(id);
        if live && !dir.exists() {
            tokio::fs::rename(&aside, &dir).await?;
            return Ok(None);
        }
        let trash = self
            .studios_root()
            .join(format!(".trash-{}", uuid::Uuid::new_v4()));
        tokio::fs::rename(&aside, &trash).await?;
        Ok(Some(trash))
    }

    /// [`Self::settle_aside`] for readers and for the end of a delete, which
    /// take the write lock only when a delete left files aside.
    async fn recover_deleted(&self, id: &str) -> Result<()> {
        if !self.deleted_dir(id).exists() {
            return Ok(());
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row_exists = sqlx::query("SELECT 1 FROM studios WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .is_some();
        let trash = self.settle_aside(id, row_exists).await?;
        tx.commit().await?;
        remove_trash(trash).await;
        Ok(())
    }

    /// Settles every Studio a delete left aside and empties the trash, e.g.
    /// after a crash. Failures are logged: the files only cost disk until the
    /// next attempt.
    async fn recover_all_deleted(&self) {
        let Ok(entries) = std::fs::read_dir(self.studios_root()) else {
            return;
        };
        let names: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        for name in names {
            if let Some(id) = name.strip_prefix(".deleted-") {
                if let Err(error) = self.recover_deleted(id).await {
                    tracing::warn!(studio = id, %error, "Studio files stay aside after delete");
                }
            } else if name.starts_with(".trash-") {
                remove_trash(Some(self.studios_root().join(name))).await;
            }
        }
    }

    fn revision_dir(&self, id: &str, revision: i64) -> PathBuf {
        self.studio_dir(id)
            .join("revisions")
            .join(revision.to_string())
    }

    pub async fn list(&self) -> Result<Vec<StudioSummary>> {
        self.recover_all_deleted().await;
        let rows = sqlx::query(
            "SELECT s.id, s.name, s.active_revision, s.updated_at, a.manifest_json, \
                    (SELECT MAX(revision) FROM studio_revisions WHERE studio_id = s.id) AS latest, \
                    EXISTS(SELECT 1 FROM studio_revisions WHERE studio_id = s.id \
                           AND status = 'awaiting_approval') AS awaiting \
             FROM studios s \
             LEFT JOIN studio_revisions a ON a.studio_id = s.id AND a.revision = s.active_revision \
             ORDER BY s.updated_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let manifest = active_manifest(row.try_get("manifest_json")?)?;
                Ok(StudioSummary {
                    id: row.try_get("id")?,
                    name: row.try_get("name")?,
                    description: manifest.as_ref().and_then(|m| m.description.clone()),
                    active_revision: row.try_get("active_revision")?,
                    entry: manifest.map(|m| m.entry),
                    latest_revision: row.try_get("latest")?,
                    awaiting_approval: row.try_get("awaiting")?,
                    updated_at: row.try_get("updated_at")?,
                })
            })
            .collect()
    }

    pub async fn detail(&self, id: &str) -> Result<StudioDetail> {
        validate_id(id)?;
        let row = sqlx::query(
            "SELECT s.name, s.active_revision, s.approved_permissions_json, a.manifest_json, \
             a.permissions_json \
             FROM studios s \
             LEFT JOIN studio_revisions a ON a.studio_id = s.id AND a.revision = s.active_revision \
             WHERE s.id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| not_found(id))?;
        let manifest = active_manifest(row.try_get("manifest_json")?)?;
        let revisions = sqlx::query(&format!(
            "SELECT {REVISION_COLUMNS} FROM studio_revisions r JOIN studios s ON s.id = r.studio_id \
             WHERE r.studio_id = ? AND (r.status = 'awaiting_approval' \
               OR r.revision = s.active_revision \
               OR r.revision > (SELECT MAX(revision) FROM studio_revisions WHERE studio_id = r.studio_id) - ?) \
             ORDER BY r.revision DESC"
        ))
        .bind(id)
        .bind(LISTED_REVISIONS)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(revision_view)
        .collect::<Result<_>>()?;
        Ok(StudioDetail {
            id: id.to_owned(),
            name: row.try_get("name")?,
            description: manifest.as_ref().and_then(|m| m.description.clone()),
            active_revision: row.try_get("active_revision")?,
            actions: manifest
                .as_ref()
                .map(|m| m.actions.clone())
                .unwrap_or_default(),
            entry: manifest.map(|m| m.entry),
            approved_permissions: permissions(
                &row.try_get::<String, _>("approved_permissions_json")?,
            )?,
            active_permissions: row
                .try_get::<Option<String>, _>("permissions_json")?
                .map(|json| permissions(&json))
                .transpose()?,
            revisions,
        })
    }

    async fn revision(&self, id: &str, revision: i64) -> Result<RevisionView> {
        let row = sqlx::query(&format!(
            "SELECT {REVISION_COLUMNS} FROM studio_revisions r JOIN studios s ON s.id = r.studio_id \
             WHERE r.studio_id = ? AND r.revision = ?"
        ))
        .bind(id)
        .bind(revision)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("studio {id} revision {revision}")))?;
        revision_view(&row)
    }

    /// Writes a new revision. It becomes active at once unless it asks for
    /// permissions the operator has not approved; once active, it rejects
    /// older revisions still awaiting approval.
    pub async fn publish(&self, request: Publish<'_>) -> Result<RevisionView> {
        let id = request.studio;
        validate_id(id)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing = sqlx::query(
            "SELECT approved_permissions_json, \
                    (SELECT MAX(revision) FROM studio_revisions WHERE studio_id = studios.id) AS latest \
             FROM studios WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let (approved, latest) = match &existing {
            Some(row) => (
                permissions(&row.try_get::<String, _>("approved_permissions_json")?)?,
                row.try_get::<Option<i64>, _>("latest")?,
            ),
            None => (Permissions::default(), None),
        };
        let trash = self.settle_aside(id, existing.is_some()).await?;

        let mut files = match latest {
            Some(latest) => read_bundle(&self.revision_dir(id, latest))?,
            None => BTreeMap::new(),
        };
        for path in &request.delete {
            validate_path(path)?;
            if files.remove(path).is_none() {
                return Err(AppError::Validation(format!(
                    "cannot delete {path}: it is not in the latest revision"
                )));
            }
        }
        for (path, content) in request.files {
            validate_path(&path)?;
            files.insert(path, content.into_bytes());
        }
        let manifest = validate_bundle(&files)?;

        let revision = latest.unwrap_or(0) + 1;
        let ready = manifest.permissions.within(&approved);
        let status = if ready { "ready" } else { "awaiting_approval" };
        let at = now();
        let byte_size: usize = files.values().map(Vec::len).sum();
        if existing.is_none() {
            sqlx::query(
                "INSERT INTO studios (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)",
            )
            .bind(id)
            .bind(&manifest.name)
            .bind(&at)
            .bind(&at)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO studio_revisions (studio_id, revision, status, manifest_json, \
             permissions_json, bundle_hash, file_count, byte_size, author, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(revision)
        .bind(status)
        .bind(serde_json::to_string(&manifest).map_err(|e| AppError::Agent(e.to_string()))?)
        .bind(
            serde_json::to_string(&manifest.permissions)
                .map_err(|e| AppError::Agent(e.to_string()))?,
        )
        .bind(bundle_hash(&files))
        .bind(files.len() as i64)
        .bind(byte_size as i64)
        .bind(request.author)
        .bind(&at)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE studios SET name = CASE WHEN ? THEN ? ELSE name END, \
             active_revision = CASE WHEN ? THEN ? ELSE active_revision END, updated_at = ? \
             WHERE id = ?",
        )
        .bind(ready)
        .bind(&manifest.name)
        .bind(ready)
        .bind(revision)
        .bind(&at)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if ready {
            reject_older_pending(&mut tx, id, revision, request.author, &at).await?;
        }
        write_bundle(&self.revision_dir(id, revision), &files).await?;
        tx.commit().await?;
        remove_trash(trash).await;
        self.revision(id, revision).await
    }

    /// The operator's decision on a revision awaiting approval. Approving adds
    /// its permissions to the approved set, activates it and rejects older
    /// revisions still awaiting approval. A revision awaiting approval is
    /// always newer than the active one: a newer ready revision rejects it.
    pub async fn decide(
        &self,
        id: &str,
        revision: i64,
        decision: Decision,
        operator: &str,
    ) -> Result<RevisionView> {
        validate_id(id)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT r.status, r.permissions_json, r.manifest_json, s.approved_permissions_json, \
                    s.active_revision \
             FROM studio_revisions r JOIN studios s ON s.id = r.studio_id \
             WHERE r.studio_id = ? AND r.revision = ?",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("studio {id} revision {revision}")))?;
        if row.try_get::<String, _>("status")? != "awaiting_approval" {
            return Err(AppError::Conflict(format!(
                "studio {id} revision {revision} is not awaiting approval"
            )));
        }
        let at = now();
        let status = match decision {
            Decision::Approve => "ready",
            Decision::Reject => "rejected",
        };
        sqlx::query(
            "UPDATE studio_revisions SET status = ?, decided_by = ?, decided_at = ? \
             WHERE studio_id = ? AND revision = ?",
        )
        .bind(status)
        .bind(operator)
        .bind(&at)
        .bind(id)
        .bind(revision)
        .execute(&mut *tx)
        .await?;
        if decision == Decision::Approve {
            reject_older_pending(&mut tx, id, revision, operator, &at).await?;
            let approved = permissions(&row.try_get::<String, _>("approved_permissions_json")?)?
                .union(&permissions(
                    &row.try_get::<String, _>("permissions_json")?,
                )?);
            let name = Manifest::parse(&row.try_get::<String, _>("manifest_json")?)?.name;
            sqlx::query(
                "UPDATE studios SET approved_permissions_json = ?, \
                 active_revision = ?, name = ?, updated_at = ? WHERE id = ?",
            )
            .bind(serde_json::to_string(&approved).map_err(|e| AppError::Agent(e.to_string()))?)
            .bind(revision)
            .bind(name)
            .bind(&at)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.revision(id, revision).await
    }

    /// Makes an earlier or later ready revision active, e.g. to roll back.
    pub async fn activate(&self, id: &str, revision: i64) -> Result<RevisionView> {
        validate_id(id)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT r.status, r.manifest_json FROM studio_revisions r \
             WHERE r.studio_id = ? AND r.revision = ?",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("studio {id} revision {revision}")))?;
        if row.try_get::<String, _>("status")? != "ready" {
            return Err(AppError::Conflict(format!(
                "studio {id} revision {revision} is not ready to run"
            )));
        }
        let name = Manifest::parse(&row.try_get::<String, _>("manifest_json")?)?.name;
        sqlx::query(
            "UPDATE studios SET active_revision = ?, name = ?, updated_at = ? WHERE id = ?",
        )
        .bind(revision)
        .bind(name)
        .bind(now())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.revision(id, revision).await
    }

    /// A file of a ready revision. Revisions awaiting approval or rejected are
    /// never served.
    pub async fn file(&self, id: &str, revision: i64, path: &str) -> Result<StudioFile> {
        validate_id(id)?;
        validate_path(path)?;
        self.recover_deleted(id).await?;
        let row = sqlx::query(
            "SELECT permissions_json FROM studio_revisions \
             WHERE studio_id = ? AND revision = ? AND status = 'ready'",
        )
        .bind(id)
        .bind(revision)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("studio {id} revision {revision}")))?;
        let policy =
            permissions(&row.try_get::<String, _>("permissions_json")?)?.content_security_policy();
        if path == BRIDGE_FILE {
            return Ok(StudioFile {
                bytes: BRIDGE_SDK.as_bytes().to_vec(),
                content_security_policy: policy,
            });
        }
        let root = self.revision_dir(id, revision);
        let file = root.join(path);
        let missing = || AppError::NotFound(format!("studio {id} revision {revision} file {path}"));
        let canonical = file.canonicalize().map_err(|_| missing())?;
        if !canonical.starts_with(root.canonicalize().map_err(|_| missing())?)
            || !canonical.is_file()
        {
            return Err(missing());
        }
        Ok(StudioFile {
            bytes: tokio::fs::read(canonical).await?,
            content_security_policy: policy,
        })
    }

    /// Every file of a revision, whatever its status, for the agent that edits
    /// it. Without a revision this is the latest one.
    pub async fn bundle(&self, id: &str, revision: Option<i64>) -> Result<StudioBundle> {
        validate_id(id)?;
        self.recover_deleted(id).await?;
        let revision: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(revision) FROM studio_revisions \
             WHERE studio_id = ? AND (? IS NULL OR revision = ?)",
        )
        .bind(id)
        .bind(revision)
        .bind(revision)
        .fetch_one(&self.pool)
        .await?;
        let revision = revision.ok_or_else(|| not_found(id))?;
        Ok(StudioBundle {
            revision,
            files: read_bundle(&self.revision_dir(id, revision))?,
        })
    }

    /// Removes the Studio and its files.
    pub async fn delete(&self, id: &str) -> Result<()> {
        self.delete_row(id).await?;
        // Under a fresh lock: the id may already belong to a new Studio.
        if let Err(error) = self.recover_deleted(id).await {
            tracing::warn!(studio = id, %error, "Studio files stay aside after delete");
        }
        Ok(())
    }

    /// Deletes the row and moves the files aside inside the same write lock,
    /// so a concurrent publish never writes into a directory that is about to
    /// be removed. A crash before the commit leaves the row, and the next
    /// reader puts the files back.
    async fn delete_row(&self, id: &str) -> Result<()> {
        validate_id(id)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let deleted = sqlx::query("DELETE FROM studios WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Err(not_found(id));
        }
        // Live until this delete commits, so a rollback keeps files recoverable.
        let trash = self.settle_aside(id, true).await?;
        let dir = self.studio_dir(id);
        if dir.exists() {
            tokio::fs::rename(&dir, self.deleted_dir(id)).await?;
        }
        tx.commit().await?;
        remove_trash(trash).await;
        Ok(())
    }
}

/// A ready revision supersedes older ones still awaiting approval.
async fn reject_older_pending(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: &str,
    revision: i64,
    by: &str,
    at: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE studio_revisions SET status = 'rejected', decided_by = ?, decided_at = ? \
         WHERE studio_id = ? AND revision < ? AND status = 'awaiting_approval'",
    )
    .bind(by)
    .bind(at)
    .bind(id)
    .bind(revision)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Removes a trash entry outside the write lock. No later delete reuses its
/// name, so this never races with a Studio that has the same id.
async fn remove_trash(trash: Option<PathBuf>) {
    let Some(trash) = trash else { return };
    let removed = match tokio::fs::remove_dir_all(&trash).await {
        Err(_) if trash.is_file() => tokio::fs::remove_file(&trash).await,
        other => other,
    };
    if let Err(error) = removed {
        tracing::warn!(path = %trash.display(), %error, "Studio trash stays on disk");
    }
}

fn active_manifest(json: Option<String>) -> Result<Option<Manifest>> {
    json.map(|json| {
        serde_json::from_str(&json)
            .map_err(|e| AppError::Agent(format!("stored studio manifest is invalid: {e}")))
    })
    .transpose()
}

fn validate_bundle(files: &BTreeMap<String, Vec<u8>>) -> Result<Manifest> {
    if files.len() > MAX_FILES {
        return Err(AppError::Validation(format!(
            "a Studio bundle may hold at most {MAX_FILES} files"
        )));
    }
    if let Some((path, _)) = files.iter().find(|(_, bytes)| bytes.len() > MAX_FILE_BYTES) {
        return Err(AppError::Validation(format!(
            "{path} is larger than {MAX_FILE_BYTES} bytes"
        )));
    }
    // Paths and their directories are unique ignoring letter case, and no
    // path is both a file and a directory.
    let mut folded: BTreeMap<String, (&str, bool)> = BTreeMap::new();
    for path in files.keys() {
        let directories = path.match_indices('/').map(|(end, _)| (&path[..end], true));
        for (prefix, is_dir) in directories.chain([(path.as_str(), false)]) {
            let (other, other_is_dir) = *folded
                .entry(prefix.to_lowercase())
                .or_insert((prefix, is_dir));
            if other != prefix {
                return Err(AppError::Validation(format!(
                    "{other} and {prefix} differ only in letter case"
                )));
            }
            if other_is_dir != is_dir {
                return Err(AppError::Validation(format!(
                    "{prefix} is both a file and a directory"
                )));
            }
        }
    }
    if files.values().map(Vec::len).sum::<usize>() > MAX_BUNDLE_BYTES {
        return Err(AppError::Validation(format!(
            "a Studio bundle may hold at most {MAX_BUNDLE_BYTES} bytes"
        )));
    }
    if files.contains_key(BRIDGE_FILE) {
        return Err(AppError::Validation(format!(
            "{BRIDGE_FILE} is the bridge SDK RushDino serves; a bundle cannot hold it"
        )));
    }
    let manifest = files
        .get(MANIFEST_FILE)
        .ok_or_else(|| AppError::Validation(format!("a Studio bundle needs {MANIFEST_FILE}")))?;
    let manifest = Manifest::parse(&String::from_utf8_lossy(manifest))?;
    if !files.contains_key(&manifest.entry) {
        return Err(AppError::Validation(format!(
            "{MANIFEST_FILE} entry {} is not in the bundle",
            manifest.entry
        )));
    }
    Ok(manifest)
}

fn bundle_hash(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut listing = String::new();
    for (path, bytes) in files {
        listing.push_str(&format!("{path}\0{}\n", sha256_hex(bytes)));
    }
    sha256_hex(listing)
}

fn read_bundle(root: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry.map_err(|e| AppError::Agent(format!("reading studio bundle: {e}")))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(root)
            .map_err(|e| AppError::Agent(e.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        files.insert(relative, std::fs::read(entry.path())?);
    }
    Ok(files)
}

async fn write_bundle(root: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    if root.exists() {
        // Left by a publish whose transaction did not commit.
        tokio::fs::remove_dir_all(root).await?;
    }
    for (path, bytes) in files {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(file, bytes).await?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
