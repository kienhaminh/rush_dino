//! A metadata-only snapshot of one desktop-owned subtree per Space.
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

const SYNC_CHUNK_TTL: Duration = Duration::from_secs(60);
const SYNC_MAX_ENTRIES: usize = 100_000;
const SYNC_MAX_CHUNKS: u32 = 1_000;
const SYNC_MAX_BUFFERS: usize = 16;

struct SyncBuffer {
    space_id: String,
    token_hash: String,
    action: String,
    truncated: bool,
    chunks: Vec<Option<Vec<LocalEntry>>>,
    received: usize,
    total_entries: usize,
    updated_at: Instant,
}

static SYNC_CHUNKS: LazyLock<Mutex<HashMap<String, SyncBuffer>>> = LazyLock::new(Mutex::default);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalRequest {
    pub action: String,
    pub token: String,
    pub device_name: String,
    #[serde(default)]
    pub entries: Vec<LocalEntry>,
    #[serde(default)]
    pub sync_id: Option<String>,
    #[serde(default)]
    pub chunk_index: Option<u32>,
    #[serde(default)]
    pub chunk_total: Option<u32>,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalEntry {
    pub id: String,
    pub path: String,
    pub kind: super::kinds::FileKind,
    pub size: Option<u64>,
    pub modified_at: Option<String>,
    #[serde(rename = "childCount")]
    pub _child_count: Option<usize>,
}

fn invalid() -> AppError {
    AppError::Validation("invalid local Space metadata".into())
}

pub(crate) fn is_sensitive_path(path: &str) -> bool {
    path.split('/').any(|part| {
        let p = part.to_ascii_lowercase();
        part.is_empty()
            || part != part.trim()
            || part.starts_with('.')
            || part.contains(':')
            || part.chars().any(char::is_control)
            || matches!(
                p.as_str(),
                "node_modules"
                    | "vendor"
                    | "cache"
                    | "caches"
                    | "secret"
                    | "secrets"
                    | "password"
                    | "passwords"
                    | "credentials"
                    | "credentials.json"
                    | "credentials.toml"
                    | "secrets.json"
                    | "id_rsa"
                    | "id_ed25519"
                    | "target"
                    | "__pycache__"
            )
            || [
                "credentials.",
                "secrets.",
                "secret.",
                "password.",
                "passwords.",
            ]
            .iter()
            .any(|prefix| p.starts_with(prefix))
            || [".pem", ".key", ".p12", ".pfx"]
                .iter()
                .any(|suffix| p.ends_with(suffix))
    })
}

fn validate_entry(entry: &LocalEntry) -> Result<()> {
    let id = uuid::Uuid::parse_str(&entry.id).map_err(|_| invalid())?;
    if id.to_string() != entry.id
        || entry.path.len() > 4096
        || super::files::clean_path(&entry.path)? != entry.path
        || is_sensitive_path(&entry.path)
        || entry.size.is_some_and(|s| s > i64::MAX as u64)
        || entry
            .modified_at
            .as_ref()
            .is_some_and(|s| chrono::DateTime::parse_from_rfc3339(s).is_err())
    {
        return Err(invalid());
    }
    Ok(())
}

fn validate_entries(entries: &[LocalEntry]) -> Result<()> {
    if entries.len() > SYNC_MAX_ENTRIES {
        return Err(invalid());
    }
    let mut ids = HashSet::with_capacity(entries.len());
    let mut paths = HashSet::with_capacity(entries.len());
    for entry in entries {
        validate_entry(entry)?;
        let id = uuid::Uuid::parse_str(&entry.id).map_err(|_| invalid())?;
        if !ids.insert(id) || !paths.insert(entry.path.to_lowercase()) {
            return Err(invalid());
        }
    }
    let kinds: HashMap<_, _> = entries.iter().map(|e| (e.path.as_str(), e.kind)).collect();
    for entry in entries {
        let mut parent = entry.path.rsplit_once('/').map(|(p, _)| p);
        while let Some(path) = parent {
            if kinds.get(path) != Some(&super::kinds::FileKind::Folder) {
                return Err(invalid());
            }
            parent = path.rsplit_once('/').map(|(p, _)| p);
        }
    }
    Ok(())
}

fn validate_header(request: &LocalRequest) -> Result<()> {
    let token = uuid::Uuid::parse_str(&request.token).map_err(|_| invalid())?;
    if token.get_version_num() != 4
        || request.device_name.trim().is_empty()
        || request.device_name.len() > 128
        || request.device_name.contains(['/', '\\', '\0'])
        || request.device_name.chars().any(char::is_control)
        || request.entries.len() > SYNC_MAX_ENTRIES
    {
        return Err(invalid());
    }
    Ok(())
}

fn valid_sync_id(sync_id: &str) -> bool {
    !sync_id.is_empty()
        && sync_id.len() <= 128
        && sync_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

async fn check_grant_pre_buffer(
    pool: &SqlitePool,
    space_id: &str,
    action: &str,
    hash: &str,
) -> Result<()> {
    match action {
        "link" => {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_local_grants WHERE space_id = ?)",
            )
            .bind(space_id)
            .fetch_one(pool)
            .await?;
            if exists {
                return Err(AppError::Conflict("this Space is already linked".into()));
            }
        }
        "relink" => {}
        _ => {
            let matched: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_local_grants WHERE space_id = ? AND token_hash = ?)",
            )
            .bind(space_id)
            .bind(hash)
            .fetch_one(pool)
            .await?;
            if !matched {
                return Err(AppError::Refused {
                    kind: rushdino_common::RefusalKind::Forbidden,
                    code: "local_link_forbidden",
                    message: "local link token does not match".into(),
                });
            }
        }
    }
    Ok(())
}

/// Applies a single-shot or chunked local Space catalog request.
/// Returns `Ok(true)` when a chunk was buffered waiting for remaining chunks,
/// or `Ok(false)` when the request completed/committed.
pub(crate) async fn apply(pool: &SqlitePool, space_id: &str, req: LocalRequest) -> Result<bool> {
    validate_header(&req)?;
    if !matches!(
        req.action.as_str(),
        "link" | "sync" | "unlink" | "check" | "relink"
    ) {
        return Err(invalid());
    }
    super::require_personal(space_id)?;
    super::store::ensure_personal_row(pool).await?;
    let hash = rushdino_common::digest::sha256_hex(req.token.as_bytes());

    let chunked = req.sync_id.is_some() || req.chunk_index.is_some() || req.chunk_total.is_some();
    let (action, device_name, entries, truncated) = if chunked {
        let sync_id = req.sync_id.as_deref().ok_or_else(invalid)?;
        let chunk_index = req.chunk_index.ok_or_else(invalid)?;
        let chunk_total = req.chunk_total.ok_or_else(invalid)?;
        if !valid_sync_id(sync_id)
            || !matches!(req.action.as_str(), "link" | "sync" | "relink")
            || chunk_total == 0
            || chunk_total > SYNC_MAX_CHUNKS
            || chunk_index >= chunk_total
        {
            return Err(invalid());
        }
        check_grant_pre_buffer(pool, space_id, &req.action, &hash).await?;
        for entry in &req.entries {
            validate_entry(entry)?;
        }
        let key = format!("{space_id}:{sync_id}");
        let mut buffers = SYNC_CHUNKS.lock().unwrap_or_else(|e| e.into_inner());
        buffers.retain(|_, buf| buf.updated_at.elapsed() < SYNC_CHUNK_TTL);
        if !buffers.contains_key(&key) {
            if buffers.len() >= SYNC_MAX_BUFFERS {
                return Err(AppError::Conflict(
                    "too many concurrent catalog syncs".into(),
                ));
            }
            buffers.insert(
                key.clone(),
                SyncBuffer {
                    space_id: space_id.to_owned(),
                    token_hash: hash.clone(),
                    action: req.action.clone(),
                    truncated: false,
                    chunks: (0..chunk_total).map(|_| None).collect(),
                    received: 0,
                    total_entries: 0,
                    updated_at: Instant::now(),
                },
            );
        }
        let Some(buf) = buffers.get_mut(&key) else {
            return Err(invalid());
        };
        if buf.space_id != space_id
            || buf.token_hash != hash
            || buf.action != req.action
            || buf.chunks.len() != chunk_total as usize
        {
            return Err(AppError::Conflict(
                "sync_id belongs to another catalog sync".into(),
            ));
        }
        let idx = chunk_index as usize;
        let replaced_len = buf.chunks[idx].as_ref().map_or(0, Vec::len);
        let new_total = buf
            .total_entries
            .saturating_sub(replaced_len)
            .saturating_add(req.entries.len());
        if new_total > SYNC_MAX_ENTRIES {
            buffers.remove(&key);
            return Err(invalid());
        }
        if buf.chunks[idx].is_none() {
            buf.received += 1;
        }
        buf.total_entries = new_total;
        buf.truncated |= req.truncated;
        buf.updated_at = Instant::now();
        buf.chunks[idx] = Some(req.entries);
        if buf.received < buf.chunks.len() {
            return Ok(true);
        }
        let finished = buffers.remove(&key).ok_or_else(invalid)?;
        let mut all_entries = Vec::with_capacity(finished.total_entries);
        for chunk in finished.chunks {
            all_entries.extend(chunk.ok_or_else(invalid)?);
        }
        validate_entries(&all_entries)?;
        (
            finished.action,
            req.device_name,
            all_entries,
            finished.truncated,
        )
    } else {
        validate_entries(&req.entries)?;
        (req.action, req.device_name, req.entries, req.truncated)
    };

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut invalidated_jobs: Vec<String> = Vec::new();
    let mut cross_device_relink = false;
    match action.as_str() {
        "link" => {
            let inserted = sqlx::query(
                "INSERT OR IGNORE INTO space_local_grants (space_id, token_hash) VALUES (?, ?)",
            )
            .bind(space_id)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
            if inserted.rows_affected() != 1 {
                return Err(AppError::Conflict("this Space is already linked".into()));
            }
            let existing_device: Option<String> = sqlx::query_scalar(
                "SELECT device_name FROM space_local_catalogs WHERE space_id = ?",
            )
            .bind(space_id)
            .fetch_optional(&mut *tx)
            .await?;
            cross_device_relink = existing_device.as_deref().is_some_and(|d| d != device_name);
        }
        "relink" => {
            let existing_device: Option<String> = sqlx::query_scalar(
                "SELECT device_name FROM space_local_catalogs WHERE space_id = ?",
            )
            .bind(space_id)
            .fetch_optional(&mut *tx)
            .await?;
            cross_device_relink = existing_device.as_deref().is_some_and(|d| d != device_name);
            invalidated_jobs = sqlx::query_scalar(
                "UPDATE space_local_jobs SET state='invalidated', lease_id=NULL \
                 WHERE space_id=? AND state IN ('waiting_for_device','running') \
                 RETURNING id",
            )
            .bind(space_id)
            .fetch_all(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO space_local_grants (space_id, token_hash) VALUES (?, ?) \
                 ON CONFLICT(space_id) DO UPDATE SET token_hash=excluded.token_hash",
            )
            .bind(space_id)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
        }
        _ => {
            // Acquire a write lock while checking the secret, so unlink/sync cannot race.
            let matched = sqlx::query(
                "UPDATE space_local_grants SET token_hash=token_hash WHERE space_id=? AND token_hash=?",
            )
            .bind(space_id)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
            if matched.rows_affected() != 1 {
                return Err(AppError::Refused {
                    kind: rushdino_common::RefusalKind::Forbidden,
                    code: "local_link_forbidden",
                    message: "local link token does not match".into(),
                });
            }
        }
    }
    if action == "check" {
        tx.commit().await?;
        return Ok(false);
    }
    if action == "unlink" {
        let invalidated: Vec<String> = sqlx::query_scalar(
            "UPDATE space_local_jobs SET state='invalidated', lease_id=NULL \
             WHERE space_id=? AND state IN ('waiting_for_device','running') \
             RETURNING id",
        )
        .bind(space_id)
        .fetch_all(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM space_local_grants WHERE space_id=?")
            .bind(space_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        super::local_jobs::forget_many(&invalidated);
        if !invalidated.is_empty() {
            super::local_jobs::notify_change();
        }
        return Ok(false);
    }
    let old =
        sqlx::query("SELECT local_id, path, active FROM space_local_entries WHERE space_id=?")
            .bind(space_id)
            .fetch_all(&mut *tx)
            .await?;
    let mut old_by_id: HashMap<String, (String, bool)> = HashMap::with_capacity(old.len());
    let mut old_by_path: HashMap<String, Vec<(String, bool)>> = HashMap::with_capacity(old.len());
    for row in old {
        let id: String = row.get("local_id");
        let path: String = row.get("path");
        let active: bool = row.get("active");
        old_by_path
            .entry(path.to_lowercase())
            .or_default()
            .push((id.clone(), active));
        old_by_id.insert(id, (path, active));
    }
    let incoming_ids: HashSet<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    // Load historical active names once so inactive/stale paths can be archived cleanly.
    let mut files_by_lower: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for row in sqlx::query(
        "SELECT id, path FROM space_files \
         WHERE space_id=? AND archived_at IS NULL AND path NOT LIKE '.rushdino-archived/%'",
    )
    .bind(space_id)
    .fetch_all(&mut *tx)
    .await?
    {
        let file_id: String = row.get("id");
        let path: String = row.get("path");
        files_by_lower
            .entry(path.to_lowercase())
            .or_default()
            .push((file_id, path));
    }

    let mut delete_entry_ids: HashSet<String> = HashSet::new();
    let mut archive_files: Vec<(String, String)> = Vec::new();

    if cross_device_relink {
        for files in files_by_lower.drain().map(|(_, v)| v) {
            archive_files.extend(files);
        }
    }

    for e in &entries {
        let lower = e.path.to_lowercase();
        let is_new_id = !old_by_id.contains_key(&e.id);
        match old_by_path.get(&lower) {
            Some(olds) => {
                let mut keep_history = false;
                let mut archived_any = false;
                for (old_id, old_active) in olds {
                    if old_id == &e.id {
                        keep_history = true;
                    } else if incoming_ids.contains(old_id.as_str()) {
                        // `old_id` is moving to a different path or swapping; its entry and history
                        // will be staged before upsert so this entry can take `e.path`.
                        keep_history = true;
                    } else if action == "sync" && *old_active && is_new_id {
                        // Active in-place atomic replacement (e.g., editor save changing inode)
                        // on a normal sync: delete old entry row and preserve history.
                        delete_entry_ids.insert(old_id.clone());
                        keep_history = true;
                    } else {
                        // Inactive/trashed path recreated with a new ID, a renamed/duplicate
                        // case-variant row colliding with the incoming path, or a relink with
                        // a new local_id (must never hijack old file history).
                        delete_entry_ids.insert(old_id.clone());
                        archived_any = true;
                    }
                }
                if archived_any && !keep_history {
                    if let Some(files) = files_by_lower.remove(&lower) {
                        archive_files.extend(files);
                    }
                }
            }
            None => {
                if let Some(files) = files_by_lower.remove(&lower) {
                    archive_files.extend(files);
                }
            }
        }
    }

    if !delete_entry_ids.is_empty() {
        let ids_vec: Vec<&str> = delete_entry_ids.iter().map(String::as_str).collect();
        for batch in ids_vec.chunks(500) {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "DELETE FROM space_local_entries WHERE space_id=",
            );
            qb.push_bind(space_id).push(" AND local_id IN (");
            let mut sep = qb.separated(", ");
            for old_id in batch {
                sep.push_bind(*old_id);
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut *tx).await?;
        }
    }
    let archive_now = super::now_iso();
    for (file_id, old_path) in archive_files {
        let archived = format!(".rushdino-archived/{file_id}/{old_path}");
        sqlx::query(
            "UPDATE space_files SET path=?, archived_at=? WHERE id=? AND space_id=? AND archived_at IS NULL",
        )
        .bind(archived)
        .bind(&archive_now)
        .bind(file_id)
        .bind(space_id)
        .execute(&mut *tx)
        .await?;
    }

    // Stage renamed paths first (including space_local_entries) so swaps and chain renames
    // do not violate UNIQUE constraints.
    let mut renamed = Vec::new();
    for e in &entries {
        if let Some((old_path, _)) = old_by_id.get(&e.id).filter(|(p, _)| p != &e.path) {
            let temporary = format!(".rushdino-stage-{}", uuid::Uuid::new_v4());
            sqlx::query("UPDATE space_local_entries SET path=? WHERE space_id=? AND local_id=?")
                .bind(&temporary)
                .bind(space_id)
                .bind(&e.id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE space_files SET path=? WHERE space_id=? AND path=?")
                .bind(&temporary)
                .bind(space_id)
                .bind(old_path)
                .execute(&mut *tx)
                .await?;
            renamed.push((temporary, &e.path));
        }
    }
    for (temporary, new_path) in renamed {
        sqlx::query("UPDATE space_files SET path=? WHERE space_id=? AND path=?")
            .bind(new_path)
            .bind(space_id)
            .bind(&temporary)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(
        "INSERT INTO space_local_catalogs (space_id, device_name, last_seen, truncated) \
         VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'), ?) \
         ON CONFLICT(space_id) DO UPDATE SET \
             device_name=excluded.device_name, \
             last_seen=excluded.last_seen, \
             truncated=excluded.truncated",
    )
    .bind(space_id)
    .bind(&device_name)
    .bind(i64::from(truncated))
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE space_local_entries SET active=0 WHERE space_id=?")
        .bind(space_id)
        .execute(&mut *tx)
        .await?;
    for batch in entries.chunks(100) {
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT INTO space_local_entries (space_id,local_id,path,kind,size,modified_at,active) ",
        );
        query.push_values(batch, |mut row, e| {
            row.push_bind(space_id)
                .push_bind(&e.id)
                .push_bind(&e.path)
                .push_bind(e.kind.as_str())
                .push_bind(e.size.map(|n| n as i64))
                .push_bind(&e.modified_at)
                .push("1");
        });
        query.push(" ON CONFLICT(space_id,local_id) DO UPDATE SET path=excluded.path,kind=excluded.kind,size=excluded.size,modified_at=excluded.modified_at,active=1");
        query.build().execute(&mut *tx).await?;
    }
    // Set-based pruning of inactive rows not referenced by active jobs or active space_files.
    sqlx::query(
        "DELETE FROM space_local_entries \
         WHERE space_id=?1 AND active=0 \
           AND NOT EXISTS ( \
               SELECT 1 FROM space_local_jobs j \
               WHERE j.space_id=space_local_entries.space_id \
                 AND (j.local_id=space_local_entries.local_id OR j.parent_local_id=space_local_entries.local_id) \
                 AND j.state IN ('waiting_for_device','running') \
           ) \
           AND NOT EXISTS ( \
               SELECT 1 FROM space_files f \
               WHERE f.space_id=space_local_entries.space_id \
                 AND f.archived_at IS NULL \
                 AND f.path NOT LIKE '.rushdino-archived/%' \
                 AND lower(f.path)=lower(space_local_entries.path) \
           )",
    )
    .bind(space_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    super::local_jobs::forget_many(&invalidated_jobs);
    if !invalidated_jobs.is_empty() {
        super::local_jobs::notify_change();
    }
    Ok(false)
}

pub(crate) async fn linked(pool: &SqlitePool, id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM space_local_catalogs WHERE space_id=?)",
    )
    .bind(id)
    .fetch_one(pool)
    .await?
        != 0)
}

pub(crate) async fn exists(pool: &SqlitePool, id: &str, path: &str) -> Result<bool> {
    if path.is_empty() {
        return linked(pool, id).await;
    }
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=? AND path=? AND active=1)",
    )
    .bind(id)
    .bind(path)
    .fetch_one(pool)
    .await?
        != 0)
}

pub(crate) async fn append_tree(
    pool: &SqlitePool,
    id: &str,
    entries: &mut Vec<Value>,
) -> Result<bool> {
    let catalog = sqlx::query(
        "SELECT device_name, last_seen, truncated, \
                NOT EXISTS(SELECT 1 FROM space_local_grants g WHERE g.space_id=c.space_id) AS needs_relink \
         FROM space_local_catalogs c WHERE space_id=?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let Some(catalog) = catalog else {
        return Ok(false);
    };
    let device: String = catalog.get("device_name");
    let last_seen: String = catalog.get("last_seen");
    let truncated: i64 = catalog.get("truncated");
    let needs_relink: bool = catalog.get("needs_relink");
    let pending = if needs_relink {
        None
    } else {
        super::local_jobs::pending(pool, id, None).await?
    };
    entries.push(json!({"path":"","pendingCheck":pending, "kind":"folder", "deviceName":device, "needsRelink":needs_relink, "lastSeen":last_seen}));
    // Catalogs synced by earlier desktops may still contain the former code kind.
    let rows = sqlx::query("SELECT local_id,path,CASE kind WHEN 'code' THEN 'text' ELSE kind END AS kind,size,modified_at
         FROM space_local_entries WHERE space_id=? AND active=1 ORDER BY path")
        .bind(id).fetch_all(pool).await?;
    for row in rows {
        entries.push(json!({"path":row.get::<String,_>("path"),"kind":row.get::<String,_>("kind"),"size":row.get::<Option<i64>,_>("size"),"modifiedAt":row.get::<Option<String>,_>("modified_at"),"localId":row.get::<String,_>("local_id"),"deviceName":device,"needsRelink":needs_relink,"lastSeen":last_seen}));
    }
    Ok(truncated != 0)
}

#[cfg(test)]
mod tests {
    use super::super::kinds::FileKind;
    use super::*;
    use crate::spaces::PERSONAL_SPACE_ID as ID;

    fn request(action: &str, token: &str, entries: Vec<LocalEntry>) -> LocalRequest {
        LocalRequest {
            action: action.into(),
            token: token.into(),
            device_name: "Test Mac".into(),
            entries,
            sync_id: None,
            chunk_index: None,
            chunk_total: None,
            truncated: false,
        }
    }
    fn entry(id: &str, path: &str) -> LocalEntry {
        LocalEntry {
            id: id.into(),
            path: path.into(),
            kind: FileKind::Doc,
            size: Some(10),
            modified_at: None,
            _child_count: None,
        }
    }
    async fn setup() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO spaces(id,name,path) VALUES (?,'Test',?)")
            .bind(ID)
            .bind(dir.path().to_str().unwrap())
            .execute(&pool)
            .await
            .unwrap();
        (dir, pool)
    }
    #[tokio::test]
    async fn legacy_code_entries_are_text_before_and_after_sync() {
        let (_dir, pool) = setup().await;
        let token = uuid::Uuid::new_v4().to_string();
        let mut file = entry(&uuid::Uuid::new_v4().to_string(), "main.rs");
        file.kind = serde_json::from_value(json!("code")).unwrap();
        apply(&pool, ID, request("link", &token, vec![file]))
            .await
            .unwrap();
        let stored: String =
            sqlx::query_scalar("SELECT kind FROM space_local_entries WHERE space_id=?")
                .bind(ID)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(stored, "text");

        sqlx::query("UPDATE space_local_entries SET kind='code' WHERE space_id=?")
            .bind(ID)
            .execute(&pool)
            .await
            .unwrap();
        let mut tree = Vec::new();
        append_tree(&pool, ID, &mut tree).await.unwrap();
        assert_eq!(tree[1]["kind"], "text");
    }

    #[tokio::test]
    async fn sync_is_authenticated_atomic_and_keeps_history_on_rename() {
        let (_dir, pool) = setup().await;
        let token = uuid::Uuid::new_v4().to_string();
        let wrong = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        apply(&pool, ID, request("link", &token, vec![entry(&id, "a.md")]))
            .await
            .unwrap();
        sqlx::raw_sql(&format!(
            "INSERT INTO space_files(id,space_id,path,conversation_id,mission_id)
                VALUES ('file','{ID}','a.md','desktop','mission');",
        ))
        .execute(&pool)
        .await
        .unwrap();
        apply(&pool, ID, request("check", &token, vec![]))
            .await
            .unwrap();
        assert!(apply(&pool, ID, request("check", &wrong, vec![]))
            .await
            .is_err());
        assert!(apply(&pool, ID, request("sync", &wrong, vec![]))
            .await
            .is_err());
        assert!(exists(&pool, ID, "a.md").await.unwrap());
        apply(&pool, ID, request("sync", &token, vec![entry(&id, "b.md")]))
            .await
            .unwrap();
        let path: String = sqlx::query_scalar("SELECT path FROM space_files")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(path, "b.md");
        apply(&pool, ID, request("sync", &token, vec![]))
            .await
            .unwrap();
        assert!(!exists(&pool, ID, "b.md").await.unwrap());
        // Recreating a trashed path with a new ID succeeds and archives the old chat
        // instead of inheriting it or bricking sync.
        let recreated_id = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            request("sync", &token, vec![entry(&recreated_id, "b.md")]),
        )
        .await
        .unwrap();
        assert!(exists(&pool, ID, "b.md").await.unwrap());
        let archived_path: String =
            sqlx::query_scalar("SELECT path FROM space_files WHERE id='file'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(archived_path, ".rushdino-archived/file/b.md");
        apply(&pool, ID, request("unlink", &token, vec![]))
            .await
            .unwrap();
        let mut tree = vec![];
        append_tree(&pool, ID, &mut tree).await.unwrap();
        assert_eq!(tree[0]["needsRelink"], true);
        assert!(apply(&pool, ID, request("sync", &token, vec![]))
            .await
            .is_err());
        assert!(apply(&pool, ID, request("check", &token, vec![]))
            .await
            .is_err());
    }

    #[test]
    fn sensitive_path_helper_blocks_all_private_and_runtime_segments() {
        for blocked in [
            "secret",
            "secrets",
            "password",
            "passwords",
            "credentials",
            "credentials.json",
            "credentials.toml",
            "credentials.yaml",
            "secrets.txt",
            "secret.env",
            "password.txt",
            "passwords.csv",
            "cert.pem",
            "tls.key",
            "store.p12",
            "bundle.pfx",
            "id_rsa",
            "id_ed25519",
            "node_modules/pkg/index.js",
            "vendor/lib.go",
            "target/debug/app",
            "__pycache__/mod.pyc",
            "cache/item",
            "caches/item",
            ".env",
            ".env.local",
            ".git/config",
            "sub/.rushdino/trash",
            "a:b.txt",
            " leading.md",
            "dir/trailing.md ",
            "bad\nname.md",
            "sub//empty.md",
        ] {
            assert!(is_sensitive_path(blocked), "{blocked} should be sensitive");
        }
        for allowed in [
            "notes.md",
            "docs/project-plan.md",
            "App.canvas/Home.svg",
            "keynote.md",
            "my-secret-notes.md",
        ] {
            assert!(!is_sensitive_path(allowed), "{allowed} should be allowed");
        }
    }

    #[tokio::test]
    async fn active_inplace_edit_preserves_history_and_swaps_and_chains_succeed() {
        let (_dir, pool) = setup().await;
        let token = uuid::Uuid::new_v4().to_string();
        let id_a = uuid::Uuid::new_v4().to_string();
        let id_b = uuid::Uuid::new_v4().to_string();
        let id_c = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            request(
                "link",
                &token,
                vec![
                    entry(&id_a, "a.md"),
                    entry(&id_b, "b.md"),
                    entry(&id_c, "c.md"),
                ],
            ),
        )
        .await
        .unwrap();
        sqlx::raw_sql(&format!(
            "INSERT INTO space_files(id,space_id,path,conversation_id,mission_id) VALUES
                ('fa','{ID}','a.md','ca','ma'),
                ('fb','{ID}','b.md','cb','mb'),
                ('fc','{ID}','c.md','cc','mc');"
        ))
        .execute(&pool)
        .await
        .unwrap();

        // Active in-place atomic replacement on a.md (new ID, old ID absent) keeps history.
        let id_a2 = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            request(
                "sync",
                &token,
                vec![
                    entry(&id_a2, "a.md"),
                    entry(&id_b, "b.md"),
                    entry(&id_c, "c.md"),
                ],
            ),
        )
        .await
        .unwrap();
        let fa_path: String = sqlx::query_scalar("SELECT path FROM space_files WHERE id='fa'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(fa_path, "a.md");

        // Swap a.md <-> b.md.
        apply(
            &pool,
            ID,
            request(
                "sync",
                &token,
                vec![
                    entry(&id_a2, "b.md"),
                    entry(&id_b, "a.md"),
                    entry(&id_c, "c.md"),
                ],
            ),
        )
        .await
        .unwrap();
        let fa_path: String = sqlx::query_scalar("SELECT path FROM space_files WHERE id='fa'")
            .fetch_one(&pool)
            .await
            .unwrap();
        let fb_path: String = sqlx::query_scalar("SELECT path FROM space_files WHERE id='fb'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((fa_path.as_str(), fb_path.as_str()), ("b.md", "a.md"));

        // Chain rename b.md -> c.md, c.md -> a.md, a.md -> b.md.
        apply(
            &pool,
            ID,
            request(
                "sync",
                &token,
                vec![
                    entry(&id_a2, "c.md"),
                    entry(&id_c, "a.md"),
                    entry(&id_b, "b.md"),
                ],
            ),
        )
        .await
        .unwrap();

        // mv a.md old.md && touch a.md (brand new file at vacated path).
        let id_new_a = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            request(
                "sync",
                &token,
                vec![
                    entry(&id_c, "old.md"),
                    entry(&id_new_a, "a.md"),
                    entry(&id_b, "b.md"),
                    entry(&id_a2, "c.md"),
                ],
            ),
        )
        .await
        .unwrap();
        let fc_path: String = sqlx::query_scalar("SELECT path FROM space_files WHERE id='fc'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(fc_path, "old.md");

        // mv b.md c.md where old c.md was deleted (both had chats).
        apply(
            &pool,
            ID,
            request(
                "sync",
                &token,
                vec![
                    entry(&id_c, "old.md"),
                    entry(&id_new_a, "a.md"),
                    entry(&id_b, "c.md"),
                ],
            ),
        )
        .await
        .unwrap();
        let fa_archived: String = sqlx::query_scalar("SELECT path FROM space_files WHERE id='fa'")
            .fetch_one(&pool)
            .await
            .unwrap();
        let fb_moved: String = sqlx::query_scalar("SELECT path FROM space_files WHERE id='fb'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(fa_archived, ".rushdino-archived/fa/c.md");
        assert_eq!(fb_moved, "c.md");
    }

    #[tokio::test]
    async fn relink_auto_ensures_personal_space_and_invalidates_old_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
            .await
            .unwrap();
        // Pre-existing row occupies path='' to verify auto-ensure never fails on UNIQUE(path).
        sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('legacy','Legacy','')")
            .execute(&pool)
            .await
            .unwrap();

        let token1 = uuid::Uuid::new_v4().to_string();
        let token2 = uuid::Uuid::new_v4().to_string();
        let id1 = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            request("link", &token1, vec![entry(&id1, "one.md")]),
        )
        .await
        .unwrap();
        let hash1 = rushdino_common::digest::sha256_hex(token1.as_bytes());
        sqlx::query(
            "INSERT INTO space_local_jobs(id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,state,lease_id) \
             VALUES ('job1',?,'op1',?,'one.md',10,'rev',?,'running','lease1')",
        )
        .bind(ID)
        .bind(&id1)
        .bind(&hash1)
        .execute(&pool)
        .await
        .unwrap();

        let id2 = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            request("relink", &token2, vec![entry(&id2, "two.md")]),
        )
        .await
        .unwrap();
        let (state, lease): (String, Option<String>) =
            sqlx::query_as("SELECT state, lease_id FROM space_local_jobs WHERE id='job1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(state, "invalidated");
        assert!(lease.is_none());
        assert!(apply(&pool, ID, request("check", &token1, vec![]))
            .await
            .is_err());
        apply(&pool, ID, request("check", &token2, vec![]))
            .await
            .unwrap();
        assert!(exists(&pool, ID, "two.md").await.unwrap());
        assert!(!exists(&pool, ID, "one.md").await.unwrap());

        // Next sync prunes previously inactive `id1` row.
        apply(
            &pool,
            ID,
            request("sync", &token2, vec![entry(&id2, "two.md")]),
        )
        .await
        .unwrap();
        let old_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM space_local_entries WHERE space_id=? AND local_id=?",
        )
        .bind(ID)
        .bind(&id1)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(old_count, 0);
    }
    #[tokio::test]
    async fn rejects_unsafe_metadata_and_non_personal_spaces() {
        let (_dir, pool) = setup().await;
        let token = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        for path in [
            "/etc/passwd",
            "../secret",
            ".env",
            ".ssh/key",
            "missing/child",
        ] {
            assert!(
                apply(&pool, ID, request("link", &token, vec![entry(&id, path)]))
                    .await
                    .is_err()
            );
        }
        assert!(apply(&pool, "other", request("link", &token, vec![]))
            .await
            .is_err());
        assert!(!linked(&pool, ID).await.unwrap());
    }

    #[tokio::test]
    async fn chunked_sync_buffers_out_of_order_and_persists_truncated() {
        let (_dir, pool) = setup().await;
        let token = uuid::Uuid::new_v4().to_string();
        let dir_id = uuid::Uuid::new_v4().to_string();
        let file_id = uuid::Uuid::new_v4().to_string();
        let sync_id = format!("sync-{}", uuid::Uuid::new_v4());
        let mut dir_entry = entry(&dir_id, "docs");
        dir_entry.kind = FileKind::Folder;
        let file_entry = entry(&file_id, "docs/plan.md");

        // Deliver chunk 1 (child) BEFORE chunk 0 (parent folder).
        let buffered = apply(
            &pool,
            ID,
            LocalRequest {
                action: "link".into(),
                token: token.clone(),
                device_name: "Mac A".into(),
                entries: vec![file_entry],
                sync_id: Some(sync_id.clone()),
                chunk_index: Some(1),
                chunk_total: Some(2),
                truncated: true,
            },
        )
        .await
        .unwrap();
        assert!(buffered);
        assert!(!linked(&pool, ID).await.unwrap());

        let buffered_final = apply(
            &pool,
            ID,
            LocalRequest {
                action: "link".into(),
                token: token.clone(),
                device_name: "Mac A".into(),
                entries: vec![dir_entry],
                sync_id: Some(sync_id),
                chunk_index: Some(0),
                chunk_total: Some(2),
                truncated: false,
            },
        )
        .await
        .unwrap();
        assert!(!buffered_final);
        assert!(exists(&pool, ID, "docs/plan.md").await.unwrap());

        let mut tree = Vec::new();
        let truncated = append_tree(&pool, ID, &mut tree).await.unwrap();
        assert!(truncated);
    }

    #[tokio::test]
    async fn cross_device_relink_archives_old_space_files() {
        let (_dir, pool) = setup().await;
        let token1 = uuid::Uuid::new_v4().to_string();
        let token2 = uuid::Uuid::new_v4().to_string();
        let id1 = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            LocalRequest {
                action: "link".into(),
                token: token1,
                device_name: "Device A".into(),
                entries: vec![entry(&id1, "notes.md")],
                sync_id: None,
                chunk_index: None,
                chunk_total: None,
                truncated: false,
            },
        )
        .await
        .unwrap();
        sqlx::raw_sql(&format!(
            "INSERT INTO space_files(id,space_id,path,conversation_id,mission_id) \
             VALUES ('fa','{ID}','notes.md','ca','ma');"
        ))
        .execute(&pool)
        .await
        .unwrap();

        let id2 = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            LocalRequest {
                action: "relink".into(),
                token: token2,
                device_name: "Device B".into(),
                entries: vec![entry(&id2, "notes.md")],
                sync_id: None,
                chunk_index: None,
                chunk_total: None,
                truncated: false,
            },
        )
        .await
        .unwrap();
        let (path, archived_at): (String, Option<String>) =
            sqlx::query_as("SELECT path, archived_at FROM space_files WHERE id='fa'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(path, ".rushdino-archived/fa/notes.md");
        assert!(archived_at.is_some());
    }

    #[tokio::test]
    async fn link_after_unlink_from_different_device_archives_old_space_files() {
        let (_dir, pool) = setup().await;
        let token1 = uuid::Uuid::new_v4().to_string();
        let token2 = uuid::Uuid::new_v4().to_string();
        let id1 = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            LocalRequest {
                action: "link".into(),
                token: token1.clone(),
                device_name: "Device A".into(),
                entries: vec![entry(&id1, "notes.md")],
                sync_id: None,
                chunk_index: None,
                chunk_total: None,
                truncated: false,
            },
        )
        .await
        .unwrap();
        sqlx::raw_sql(&format!(
            "INSERT INTO space_files(id,space_id,path,conversation_id,mission_id) \
             VALUES ('fa','{ID}','notes.md','ca','ma');"
        ))
        .execute(&pool)
        .await
        .unwrap();
        apply(
            &pool,
            ID,
            LocalRequest {
                action: "unlink".into(),
                token: token1,
                device_name: "Device A".into(),
                entries: vec![],
                sync_id: None,
                chunk_index: None,
                chunk_total: None,
                truncated: false,
            },
        )
        .await
        .unwrap();

        let id2 = uuid::Uuid::new_v4().to_string();
        apply(
            &pool,
            ID,
            LocalRequest {
                action: "link".into(),
                token: token2,
                device_name: "Device B".into(),
                entries: vec![entry(&id2, "notes.md")],
                sync_id: None,
                chunk_index: None,
                chunk_total: None,
                truncated: false,
            },
        )
        .await
        .unwrap();
        let (path, archived_at): (String, Option<String>) =
            sqlx::query_as("SELECT path, archived_at FROM space_files WHERE id='fa'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(path, ".rushdino-archived/fa/notes.md");
        assert!(archived_at.is_some());
    }
}
