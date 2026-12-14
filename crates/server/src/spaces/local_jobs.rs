//! Durable requests to the linked device, scoped to the grant and requesting conversation.
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

// Never bind file bodies to SQLite (including the WAL). A restart or expiry
// loses the payload, so the desktop must fail closed on an absent write.
type Payloads = HashMap<String, (Instant, Value)>;
static PAYLOADS: LazyLock<Mutex<Payloads>> = LazyLock::new(Mutex::default);
const TTL: Duration = Duration::from_secs(600);

fn remember(id: &str, value: Value) -> Result<()> {
    let mut cache = PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, (at, _)| at.elapsed() < TTL);
    if cache.len() >= 128 && !cache.contains_key(id) {
        return Err(AppError::Conflict("Desktop transfer queue full".into()));
    }
    let now = Instant::now();
    cache.insert(id.to_owned(), (now, value));
    let key = id.to_owned();
    tokio::spawn(async move {
        tokio::time::sleep(TTL).await;
        let mut cache = PAYLOADS.lock().unwrap_or_else(|e| e.into_inner());
        if cache.get(&key).is_some_and(|(at, _)| *at == now) {
            cache.remove(&key);
        }
    });
    Ok(())
}
fn payload(id: &str) -> Option<Value> {
    PAYLOADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .filter(|(at, _)| at.elapsed() < TTL)
        .map(|(_, v)| v.clone())
}
pub(crate) enum Creation<'a> {
    Template(&'a str),
    Text {
        content: String,
        revision: Option<String>,
    },
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    action: String,
    #[serde(default)]
    token: String,
    job_id: Option<String>,
    lease_id: Option<String>,
    result: Option<String>,
    #[serde(default)]
    bot_access: bool,
    #[serde(default)]
    supports_create: bool,
}

async fn grant(pool: &SqlitePool, space: &str, token: &str) -> Result<String> {
    let hash = rushdino_common::digest::sha256_hex(token);
    let found: Option<String> =
        sqlx::query_scalar("SELECT token_hash FROM space_local_grants WHERE space_id = ?")
            .bind(space)
            .fetch_optional(pool)
            .await?;
    // Hashes have fixed length. Compare every byte to avoid exposing a partial match.
    let expected = found.unwrap_or_default();
    if expected.len() != hash.len()
        || expected
            .bytes()
            .zip(hash.bytes())
            .fold(0u8, |a, (x, y)| a | (x ^ y))
            != 0
    {
        return Err(AppError::forbidden(
            "local_grant_invalid",
            "device grant is invalid or revoked",
        ));
    }
    Ok(hash)
}

/// Enqueue a check of the metadata already shared by the device.
pub(crate) async fn enqueue(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
) -> Result<Value> {
    enqueue_inner(pool, space, path, operation, "check", "", "").await
}

pub(crate) async fn enqueue_content(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    kind: &str,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    if !matches!(kind, "read" | "render")
        || actor.trim().is_empty()
        || conversation.trim().is_empty()
    {
        return Err(AppError::Validation(
            "content job requires kind, actor and conversation".into(),
        ));
    }
    enqueue_inner(pool, space, path, operation, kind, actor, conversation).await
}

/// Request creation in the linked device's existing directory.
pub(crate) async fn enqueue_create(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    creation: Creation<'_>,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    let mut body = None;
    let signature;
    let template = match creation {
        Creation::Template(t) => t,
        Creation::Text { content, revision } => {
            if content.len() > 1024 * 1024
                || revision.as_ref().is_some_and(|r| r.len() > 256)
                || path.to_ascii_lowercase().ends_with(".rdvideo")
            {
                return Err(AppError::Validation("Invalid local text save".into()));
            }
            let value = json!({"content":content,"revision":revision});
            signature = format!(
                "write:{}",
                rushdino_common::digest::sha256_hex(value.to_string())
            );
            body = Some(value);
            &signature
        }
    };
    let extension = match template {
        "doc" => Some(".md"),
        "file" => None,
        _ if body.is_some() => None,
        "song" => Some(".song"),
        "video" => Some(".rdvideo"),
        "canvas" => Some(".canvas"),
        "svg_frame" => Some(".svg"),
        "folder" => None,
        _ => return Err(AppError::Validation("invalid create template".into())),
    };
    let invalid = || AppError::Validation("invalid local create destination".into());
    if !path.starts_with("@local/")
        || path.len() > 4096
        || super::files::clean_path(path)? != path
        || path.split('/').skip(1).any(|part| {
            part.is_empty()
                || part.starts_with('.')
                || part.contains('\\')
                || part.chars().any(char::is_control)
        })
        || extension.is_some_and(|ext| !path.to_ascii_lowercase().ends_with(ext))
        || operation.trim().is_empty()
        || operation.len() > 200
        || actor.trim().is_empty()
        || conversation.trim().is_empty()
    {
        return Err(invalid());
    }
    let parent = path.rsplit_once('/').ok_or_else(invalid)?.0;
    let row = sqlx::query("SELECT token_hash FROM space_local_grants WHERE space_id=? AND (?='@local' OR EXISTS (SELECT 1 FROM space_local_entries WHERE space_id=? AND path=? AND (kind='folder' OR (?='svg_frame' AND kind='canvas')) AND active=1))")
        .bind(space).bind(parent).bind(space).bind(parent).bind(template).fetch_optional(pool).await?
        .ok_or_else(|| AppError::NotFound("linked device or parent folder".into()))?;
    let grant_hash: String = row.try_get("token_hash")?;
    // An existing request may be retried after the device has already created the file.
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM space_local_jobs WHERE space_id=? AND operation_id=?")
            .bind(space)
            .bind(operation)
            .fetch_optional(pool)
            .await?;
    if let (None, Some(revision)) = (
        &existing,
        body.as_ref().and_then(|v| v["revision"].as_str()),
    ) {
        let modified: Option<String> = sqlx::query_scalar("SELECT modified_at FROM space_local_entries WHERE space_id=? AND path=? AND active=1 AND kind NOT IN ('folder','canvas')").bind(space).bind(path).fetch_optional(pool).await?.flatten();
        if modified.as_deref() != Some(revision) {
            return Err(AppError::Conflict(
                "Read the current file before saving".into(),
            ));
        }
    } else if existing.is_none() {
        let occupied: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=? AND active=1 AND lower(path)=lower(?))")
            .bind(space).bind(path).fetch_one(pool).await?;
        if occupied != 0 {
            return Err(AppError::Conflict(
                "local destination already exists".into(),
            ));
        }
    }
    let id = Uuid::new_v4().to_string();
    if let (None, Some(value)) = (&existing, body) {
        remember(&id, value)?;
    }
    sqlx::query("INSERT INTO space_local_jobs (id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,kind,actor,conversation) SELECT ?,?,?,?,?,0,'',?,'create',?,? WHERE EXISTS (SELECT 1 FROM space_local_grants WHERE space_id=? AND token_hash=?) ON CONFLICT(space_id,operation_id) DO NOTHING")
        .bind(id).bind(space).bind(operation).bind(template).bind(path).bind(&grant_hash).bind(actor).bind(conversation).bind(space).bind(&grant_hash).execute(pool).await?;
    let matches: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_local_jobs WHERE space_id=? AND operation_id=? AND local_id=? AND path=? AND grant_hash=? AND kind='create' AND actor=? AND conversation=?")
        .bind(space).bind(operation).bind(template).bind(path).bind(&grant_hash).bind(actor).bind(conversation).fetch_one(pool).await?;
    if matches == 0 {
        return Err(AppError::Conflict(
            "operation_id belongs to another request or access was revoked".into(),
        ));
    }
    status_inner(pool, space, operation, "content", actor, conversation).await
}

async fn enqueue_inner(
    pool: &SqlitePool,
    space: &str,
    path: &str,
    operation: &str,
    kind: &str,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    if !path.starts_with("@local/") {
        return Err(AppError::Validation("path must start with @local/".into()));
    }
    if operation.trim().is_empty() || operation.len() > 200 {
        return Err(AppError::Validation(
            "operation_id is required (maximum 200 characters)".into(),
        ));
    }
    let row = sqlx::query("SELECT e.local_id, e.path, e.size, e.modified_at, g.token_hash FROM space_local_entries e JOIN space_local_grants g ON g.space_id=e.space_id WHERE e.space_id=? AND e.path=? AND e.active=1 AND e.kind NOT IN ('folder','canvas')")
        .bind(space).bind(path).fetch_optional(pool).await?.ok_or_else(|| AppError::NotFound("linked local file or device grant".into()))?;
    let size: Option<i64> = row.try_get("size")?;
    let modified: Option<String> = row.try_get("modified_at")?;
    let size = size.ok_or_else(|| {
        AppError::Validation("file has no shared size revision; resync device".into())
    })?;
    let modified = modified.ok_or_else(|| {
        AppError::Validation("file has no shared modification revision; resync device".into())
    })?;
    let local_id: String = row.try_get("local_id")?;
    let grant_hash: String = row.try_get("token_hash")?;
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO space_local_jobs (id,space_id,operation_id,local_id,path,size,modified_at,grant_hash,kind,actor,conversation) SELECT ?,?,?,?,?,?,?,?,?,?,? WHERE EXISTS (SELECT 1 FROM space_local_grants WHERE space_id=? AND token_hash=?) ON CONFLICT(space_id,operation_id) DO NOTHING")
        .bind(&id).bind(space).bind(operation).bind(&local_id).bind(path).bind(size).bind(&modified).bind(&grant_hash).bind(kind).bind(actor).bind(conversation).bind(space).bind(&grant_hash).execute(pool).await?;
    let matches: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM space_local_jobs WHERE space_id=? AND operation_id=? AND local_id=? AND grant_hash=? AND kind=? AND actor=? AND conversation=?")
        .bind(space).bind(operation).bind(&local_id).bind(&grant_hash).bind(kind).bind(actor).bind(conversation).fetch_one(pool).await?;
    if matches == 0 {
        return Err(AppError::Conflict(
            "operation_id belongs to another request or access was revoked".into(),
        ));
    }
    let scope = if kind == "check" { "check" } else { "content" };
    let job = status_inner(pool, space, operation, scope, actor, conversation).await?;
    if job["path"] != path || job["size"] != size || job["modifiedAt"] != modified {
        return Err(AppError::Conflict(
            "operation_id belongs to a different file revision".into(),
        ));
    }
    Ok(job)
}

pub(crate) async fn status(pool: &SqlitePool, space: &str, operation: &str) -> Result<Value> {
    status_inner(pool, space, operation, "check", "", "").await
}
pub(crate) async fn status_for(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    if conversation.is_empty() {
        return status(pool, space, operation).await;
    }
    status_inner(pool, space, operation, "content", actor, conversation).await
}
async fn status_inner(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    scope: &str,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    let allowed: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM space_local_jobs WHERE space_id=? AND operation_id=? AND (kind='check' OR (?='content' AND kind!='check' AND actor=? AND conversation=?)))")
        .bind(space).bind(operation).bind(scope).bind(actor).bind(conversation).fetch_one(pool).await?;
    if allowed == 0 {
        return Err(AppError::NotFound("local job".into()));
    }
    sqlx::query("UPDATE space_local_jobs SET state='expired' WHERE space_id=? AND operation_id=? AND state IN ('waiting_for_device','running') AND expires_at <= datetime('now')")
        .bind(space).bind(operation).execute(pool).await?;
    sqlx::query("UPDATE space_local_jobs SET state='invalidated' WHERE space_id=? AND operation_id=? AND state IN ('waiting_for_device','running') AND (NOT EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=space_local_jobs.space_id AND g.token_hash=space_local_jobs.grant_hash) OR (kind!='create' AND NOT EXISTS (SELECT 1 FROM space_local_entries e WHERE e.space_id=space_local_jobs.space_id AND e.local_id=space_local_jobs.local_id AND e.active=1 AND e.path=space_local_jobs.path AND e.size=space_local_jobs.size AND e.modified_at=space_local_jobs.modified_at)))")
        .bind(space).bind(operation).execute(pool).await?;
    let row = sqlx::query("SELECT id,path,size,modified_at,state,result FROM space_local_jobs WHERE space_id=? AND operation_id=?")
        .bind(space).bind(operation).fetch_optional(pool).await?.ok_or_else(|| AppError::NotFound("local job".into()))?;
    let mut result = row.try_get::<Option<String>, _>("result")?;
    if let Some(key) = result.as_deref().filter(|v| v.starts_with("read:")) {
        result = Some(
            payload(key)
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| "expired; request another read".into()),
        );
    }
    Ok(
        json!({"id":row.try_get::<String,_>("id")?, "path":row.try_get::<String,_>("path")?, "size":row.try_get::<i64,_>("size")?, "modifiedAt":row.try_get::<String,_>("modified_at")?, "state":row.try_get::<String,_>("state")?, "result":result}),
    )
}

pub(crate) async fn cancel(pool: &SqlitePool, space: &str, operation: &str) -> Result<Value> {
    status(pool, space, operation).await?;
    sqlx::query("UPDATE space_local_jobs SET state='cancelled', lease_id=NULL WHERE space_id=? AND operation_id=? AND kind='check' AND state IN ('waiting_for_device','running')")
        .bind(space).bind(operation).execute(pool).await?;
    status(pool, space, operation).await
}

pub(crate) async fn cancel_for(
    pool: &SqlitePool,
    space: &str,
    operation: &str,
    actor: &str,
    conversation: &str,
) -> Result<Value> {
    if conversation.is_empty() {
        return cancel(pool, space, operation).await;
    }
    status_for(pool, space, operation, actor, conversation).await?;
    sqlx::query("UPDATE space_local_jobs SET state='cancelled', lease_id=NULL WHERE space_id=? AND operation_id=? AND (kind='check' OR (kind!='check' AND actor=? AND conversation=?)) AND state IN ('waiting_for_device','running')")
        .bind(space).bind(operation).bind(actor).bind(conversation).execute(pool).await?;
    status_for(pool, space, operation, actor, conversation).await
}

/// Only pending work for a current grant and revision belongs in the operator UI.
pub(super) async fn pending(
    pool: &SqlitePool,
    space: &str,
    path: Option<&str>,
) -> Result<Option<Value>> {
    let row = sqlx::query(
        "SELECT j.id,j.path,j.state,j.kind,c.device_name FROM space_local_jobs j
      JOIN space_local_grants g ON g.space_id=j.space_id AND g.token_hash=j.grant_hash
      JOIN space_local_catalogs c ON c.space_id=j.space_id
      WHERE j.space_id=?1 AND (?2 IS NULL OR j.path=?2) AND (j.kind='create' OR EXISTS (SELECT 1 FROM space_local_entries e WHERE e.space_id=j.space_id AND e.local_id=j.local_id AND e.active=1 AND e.path=j.path AND e.size=j.size AND e.modified_at=j.modified_at))
        AND j.state IN ('waiting_for_device','running') AND j.expires_at>datetime('now')
      ORDER BY j.created_at,j.id LIMIT 1",
    )
    .bind(space)
    .bind(path)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| {
        json!({"id":r.get::<String,_>("id"),"path":r.get::<String,_>("path"),
        "running":r.get::<String,_>("state")=="running","device":r.get::<String,_>("device_name"),"kind":r.get::<String,_>("kind")})
    }))
}

/// The linked device claims one job and returns a bounded receipt. A fresh grant is checked on every request.
pub async fn handle(
    State(state): State<AppState>,
    Path(space): Path<String>,
    Json(req): Json<Request>,
) -> Result<Json<Value>> {
    super::require_personal(&space)?;
    execute(&state.pool(), &space, req).await
}

async fn execute(pool: &SqlitePool, space: &str, req: Request) -> Result<Json<Value>> {
    // The signed operator can cancel a check even while its owner is offline.
    // Claiming and completing always require the owner's grant.
    if req.action == "cancel" {
        let id = req
            .job_id
            .ok_or_else(|| AppError::Validation("jobId required".into()))?;
        let row = sqlx::query("UPDATE space_local_jobs SET state=CASE WHEN state IN ('waiting_for_device','running') THEN 'cancelled' ELSE state END, lease_id=CASE WHEN state IN ('waiting_for_device','running') THEN NULL ELSE lease_id END WHERE id=? AND space_id=? RETURNING state")
            .bind(id).bind(space).fetch_optional(pool).await?.ok_or_else(|| AppError::NotFound("local job".into()))?;
        return Ok(Json(
            json!({"ok":true,"state":row.try_get::<String,_>("state")?}),
        ));
    }
    let grant_hash = grant(pool, space, &req.token).await?;
    match req.action.as_str() {
        "claim" => {
            // A re-link cannot inherit work authorized for an earlier grant. A changed
            // catalog revision requires a fresh request rather than running stale work.
            sqlx::query("UPDATE space_local_jobs SET state='invalidated' WHERE space_id=? AND state IN ('waiting_for_device','running') AND (grant_hash != ? OR (kind!='create' AND NOT EXISTS (SELECT 1 FROM space_local_entries e WHERE e.space_id=space_local_jobs.space_id AND e.local_id=space_local_jobs.local_id AND e.active=1 AND e.path=space_local_jobs.path AND e.size=space_local_jobs.size AND e.modified_at=space_local_jobs.modified_at)))")
                .bind(space).bind(&grant_hash).execute(pool).await?;
            let lease = Uuid::new_v4().to_string();
            let row = sqlx::query("UPDATE space_local_jobs SET state='running',lease_id=?,lease_until=datetime('now','+2 minutes') WHERE id=(SELECT j.id FROM space_local_jobs j WHERE j.space_id=? AND j.grant_hash=? AND (j.kind='create' OR EXISTS (SELECT 1 FROM space_local_entries e WHERE e.space_id=j.space_id AND e.local_id=j.local_id AND e.active=1 AND e.path=j.path AND e.size=j.size AND e.modified_at=j.modified_at)) AND (j.kind='check' OR (j.kind='create' AND ?) OR (j.kind IN ('read','render') AND ?)) AND j.expires_at > datetime('now') AND EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=j.space_id AND g.token_hash=j.grant_hash) AND (j.state='waiting_for_device' OR (j.state='running' AND j.lease_until <= datetime('now'))) ORDER BY j.created_at,j.id LIMIT 1) RETURNING id,local_id,path,size,modified_at,kind")
                .bind(&lease).bind(space).bind(&grant_hash).bind(req.supports_create).bind(req.bot_access).fetch_optional(pool).await?;
            let mut job = row.map(|row| -> Result<Value> { Ok(json!({"id":row.try_get::<String,_>("id")?,"localId":row.try_get::<String,_>("local_id")?,"path":row.try_get::<String,_>("path")?,"size":row.try_get::<i64,_>("size")?,"modifiedAt":row.try_get::<String,_>("modified_at")?,"leaseId":lease,"kind":row.try_get::<String,_>("kind")?})) }).transpose()?;
            if let Some(job) = job.as_mut() {
                if job["kind"] == "create"
                    && job["localId"]
                        .as_str()
                        .is_some_and(|t| t.starts_with("write:"))
                {
                    job["write"] =
                        payload(job["id"].as_str().unwrap_or_default()).unwrap_or(Value::Null);
                }
            }
            Ok(Json(json!({"job":job})))
        }
        "renew" => {
            let id = req
                .job_id
                .ok_or_else(|| AppError::Validation("jobId required".into()))?;
            let lease = req
                .lease_id
                .ok_or_else(|| AppError::Validation("leaseId required".into()))?;
            let changed = sqlx::query("UPDATE space_local_jobs SET lease_until=datetime('now','+2 minutes') WHERE id=? AND space_id=? AND grant_hash=? AND kind IN ('read','render','create') AND state='running' AND lease_id=? AND lease_until>datetime('now') AND expires_at>datetime('now') AND EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=space_local_jobs.space_id AND g.token_hash=space_local_jobs.grant_hash) AND (kind='create' OR EXISTS (SELECT 1 FROM space_local_entries e WHERE e.space_id=space_local_jobs.space_id AND e.local_id=space_local_jobs.local_id AND e.active=1 AND e.path=space_local_jobs.path AND e.size=space_local_jobs.size AND e.modified_at=space_local_jobs.modified_at))")
                .bind(id).bind(space).bind(&grant_hash).bind(lease).execute(pool).await?.rows_affected();
            if changed == 0 {
                return Err(AppError::Conflict(
                    "job lease, grant, or revision is no longer valid".into(),
                ));
            }
            Ok(Json(json!({"ok":true})))
        }
        "complete" => {
            let id = req
                .job_id
                .ok_or_else(|| AppError::Validation("jobId required".into()))?;
            let lease = req
                .lease_id
                .ok_or_else(|| AppError::Validation("leaseId required".into()))?;
            let result = req
                .result
                .ok_or_else(|| AppError::Validation("result required".into()))?;
            let row = sqlx::query(
                "SELECT kind,path FROM space_local_jobs WHERE id=? AND space_id=? AND grant_hash=?",
            )
            .bind(&id)
            .bind(space)
            .bind(&grant_hash)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::NotFound("local job".into()))?;
            let kind: String = row.try_get("kind")?;
            let path: String = row.try_get("path")?;
            let valid = (kind != "create" && matches!(result.as_str(), "changed" | "unavailable"))
                || match kind.as_str() {
                    "check" => result == "available",
                    "read" => {
                        result == "failed"
                            || result
                                .strip_prefix("text:")
                                .is_some_and(|text| text.len() <= 32768)
                    }
                    "render" => result == "failed" || result == format!("@local/Render-{id}.mp4"),
                    "create" => result == "failed" || result == path,
                    _ => false,
                };
            if !valid {
                return Err(AppError::Validation("invalid local job receipt".into()));
            }
            let result = if result.starts_with("text:") {
                let key = format!(
                    "read:{id}:{lease}:{}",
                    rushdino_common::digest::sha256_hex(&result)
                );
                if payload(&key).is_none() {
                    remember(&key, json!(result))?;
                }
                key
            } else {
                result
            };
            let changed = sqlx::query("UPDATE space_local_jobs SET state='completed',result=? WHERE id=? AND space_id=? AND grant_hash=? AND state='running' AND lease_id=? AND lease_until > datetime('now') AND expires_at > datetime('now') AND EXISTS (SELECT 1 FROM space_local_grants g WHERE g.space_id=space_local_jobs.space_id AND g.token_hash=space_local_jobs.grant_hash) AND (kind='create' OR EXISTS (SELECT 1 FROM space_local_entries e WHERE e.space_id=space_local_jobs.space_id AND e.local_id=space_local_jobs.local_id AND e.active=1 AND e.path=space_local_jobs.path AND e.size=space_local_jobs.size AND e.modified_at=space_local_jobs.modified_at))")
                .bind(&result).bind(&id).bind(space).bind(&grant_hash).bind(&lease).execute(pool).await?.rows_affected();
            if changed == 0 {
                let existing: Option<String> = sqlx::query_scalar("SELECT result FROM space_local_jobs WHERE id=? AND space_id=? AND grant_hash=? AND state='completed' AND lease_id=?")
                    .bind(&id).bind(space).bind(&grant_hash).bind(&lease).fetch_optional(pool).await?;
                if existing.as_deref() != Some(&result) {
                    return Err(AppError::Conflict(
                        "job lease, grant, or revision is no longer valid".into(),
                    ));
                }
            }
            Ok(Json(json!({"ok":true})))
        }
        _ => Err(AppError::Validation("unknown local job action".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(action: &str, job: Option<&Value>) -> Request {
        Request {
            action: action.into(),
            token: "device-token".into(),
            job_id: job.map(|j| j["id"].as_str().unwrap().to_owned()),
            lease_id: job.map(|j| j["leaseId"].as_str().unwrap().to_owned()),
            result: job.map(|_| "available".into()),
            bot_access: false,
            supports_create: false,
        }
    }

    #[tokio::test]
    async fn claims_receipts_and_revocations_obey_job_state() {
        let temp = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&temp.path().join("test.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('s','Space','/test')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES ('s',?)")
            .bind(rushdino_common::digest::sha256_hex("device-token"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES ('s','file','@local/file.txt','text',5,'rev')").execute(&pool).await.unwrap();
        enqueue(&pool, "s", "@local/file.txt", "done")
            .await
            .unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        assert_eq!(job["localId"], "file");
        assert!(execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].is_null());
        let _ = execute(&pool, "s", request("complete", Some(&job)))
            .await
            .unwrap();
        let _ = execute(&pool, "s", request("complete", Some(&job)))
            .await
            .unwrap();
        let mut different = request("complete", Some(&job));
        different.result = Some("changed".into());
        assert!(execute(&pool, "s", different).await.is_err());

        enqueue(&pool, "s", "@local/file.txt", "lease")
            .await
            .unwrap();
        let old = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        sqlx::query(
            "UPDATE space_local_jobs SET lease_until=datetime('now','-1 second') WHERE id=?",
        )
        .bind(old["id"].as_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
        let renewed = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        assert_eq!(old["id"], renewed["id"]);
        assert_ne!(old["leaseId"], renewed["leaseId"]);
        assert!(execute(&pool, "s", request("complete", Some(&old)))
            .await
            .is_err());
        let _ = execute(&pool, "s", request("complete", Some(&renewed)))
            .await
            .unwrap();

        enqueue(&pool, "s", "@local/file.txt", "cancel")
            .await
            .unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        let mut stop = request("cancel", Some(&job));
        stop.token.clear();
        assert_eq!(
            execute(&pool, "s", stop).await.unwrap().0["state"],
            "cancelled"
        );
        assert!(execute(&pool, "s", request("complete", Some(&job)))
            .await
            .is_err());

        enqueue(&pool, "s", "@local/file.txt", "stale")
            .await
            .unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        sqlx::query("UPDATE space_local_entries SET modified_at='new' WHERE space_id='s'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(execute(&pool, "s", request("complete", Some(&job)))
            .await
            .is_err());
        assert_eq!(
            status(&pool, "s", "stale").await.unwrap()["state"],
            "invalidated"
        );

        enqueue(&pool, "s", "@local/file.txt", "revoked")
            .await
            .unwrap();
        let job = execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].clone();
        sqlx::query("DELETE FROM space_local_grants WHERE space_id='s'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(execute(&pool, "s", request("complete", Some(&job)))
            .await
            .is_err());
        assert_eq!(
            status(&pool, "s", "revoked").await.unwrap()["state"],
            "invalidated"
        );
    }
    #[tokio::test]
    async fn content_jobs_require_grant_and_are_conversation_scoped() {
        let temp = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&temp.path().join("test.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('s','Space','/test')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES ('s',?)")
            .bind(rushdino_common::digest::sha256_hex("device-token"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind,size,modified_at) VALUES ('s','file','@local/file.txt','text',5,'rev')").execute(&pool).await.unwrap();
        enqueue_content(&pool, "s", "@local/file.txt", "op", "read", "bot", "chat")
            .await
            .unwrap();
        assert!(status(&pool, "s", "op").await.is_err());
        assert!(cancel(&pool, "s", "op").await.is_err());
        assert!(status_for(&pool, "s", "op", "other", "chat").await.is_err());
        assert!(cancel_for(&pool, "s", "op", "bot", "other").await.is_err());
        assert!(execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].is_null());
        let mut claim = request("claim", None);
        claim.bot_access = true;
        let job = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        assert_eq!(job["kind"], "read");
        let mut receipt = request("complete", Some(&job));
        receipt.result = Some("text:hello".into());
        let _ = execute(&pool, "s", request("renew", Some(&job)))
            .await
            .unwrap();
        let _ = execute(&pool, "s", receipt).await.unwrap();
        assert_eq!(
            status_for(&pool, "s", "op", "bot", "chat").await.unwrap()["result"],
            "text:hello"
        );
        let stored: String =
            sqlx::query_scalar("SELECT result FROM space_local_jobs WHERE operation_id='op'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(stored.starts_with("read:") && !stored.contains("hello"));
        let write = |rev: &str| {
            enqueue_create(
                &pool,
                "s",
                "@local/file.txt",
                "save",
                Creation::Text {
                    content: "replacement text".into(),
                    revision: Some(rev.into()),
                },
                "bot",
                "chat",
            )
        };
        assert!(write("stale").await.is_err());
        write("rev").await.unwrap();
        let mut claim = request("claim", None);
        claim.supports_create = true;
        let claimed = execute(&pool, "s", claim).await.unwrap().0;
        assert_eq!(claimed["job"]["write"]["content"], "replacement text");
        assert_eq!(claimed["job"]["write"]["revision"], "rev");
        assert!(!claimed["job"]["localId"]
            .as_str()
            .unwrap()
            .contains("replacement"));
        let mut stop = request("cancel", Some(&job));
        stop.token.clear();
        assert_eq!(
            execute(&pool, "s", stop).await.unwrap().0,
            json!({"ok":true,"state":"completed"})
        );
    }
    #[tokio::test]
    async fn create_jobs_are_scoped_and_require_a_capable_device() {
        let temp = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&temp.path().join("test.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO spaces(id,name,path) VALUES ('s','Space','/test')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO space_local_grants(space_id,token_hash) VALUES ('s',?)")
            .bind(rushdino_common::digest::sha256_hex("device-token"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO space_local_entries(space_id,local_id,path,kind) VALUES ('s','dir','@local/dir','folder')").execute(&pool).await.unwrap();
        let create = || {
            enqueue_create(
                &pool,
                "s",
                "@local/dir/Theme.song",
                "op",
                Creation::Template("song"),
                "bot",
                "chat",
            )
        };
        let original = create().await.unwrap();
        assert_eq!(create().await.unwrap()["id"], original["id"]);
        assert!(enqueue_create(
            &pool,
            "s",
            "@local/dir/Other.song",
            "op",
            Creation::Template("song"),
            "bot",
            "chat"
        )
        .await
        .is_err());
        assert!(status_for(&pool, "s", "op", "other", "chat").await.is_err());
        assert!(execute(&pool, "s", request("claim", None)).await.unwrap().0["job"].is_null());
        let mut claim = request("claim", None);
        claim.supports_create = true;
        let job = execute(&pool, "s", claim).await.unwrap().0["job"].clone();
        assert_eq!(job["localId"], "song");
        assert_eq!(job["kind"], "create");
        let _ = execute(&pool, "s", request("renew", Some(&job)))
            .await
            .unwrap();
        let mut receipt = request("complete", Some(&job));
        receipt.result = Some("@local/dir/wrong.song".into());
        assert!(execute(&pool, "s", receipt).await.is_err());
        let mut receipt = request("complete", Some(&job));
        receipt.result = Some("@local/dir/Theme.song".into());
        let _ = execute(&pool, "s", receipt).await.unwrap();
        assert_eq!(
            status_for(&pool, "s", "op", "bot", "chat").await.unwrap()["state"],
            "completed"
        );
        assert!(enqueue_create(
            &pool,
            "s",
            "@local/missing/Theme.song",
            "bad",
            Creation::Template("song"),
            "bot",
            "chat"
        )
        .await
        .is_err());
        assert!(enqueue_create(
            &pool,
            "s",
            "@local/../Theme.song",
            "bad",
            Creation::Template("song"),
            "bot",
            "chat"
        )
        .await
        .is_err());
    }
}
