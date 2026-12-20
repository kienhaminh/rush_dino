//! Durable, immutable snapshots uploaded in independently retriable pieces.
use futures::TryStreamExt;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

pub const PIECE_MAX: usize = 1024 * 1024;
pub(crate) const SOURCE_MAX: u64 = 4 * 1024 * 1024 * 1024;
const TOTAL_MAX: i64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub conversation_id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub written: u64,
    pub ready: bool,
    #[serde(skip)]
    generation: i64,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartRequest {
    pub conversation_id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}
fn source(row: sqlx::sqlite::SqliteRow) -> Source {
    Source {
        id: row.get("id"),
        conversation_id: row.get("conversation_id"),
        name: row.get("name"),
        size: row.get::<i64, _>("size") as u64,
        sha256: row.get("sha256"),
        written: row.get::<i64, _>("written") as u64,
        ready: row.get::<i64, _>("ready") != 0,
        generation: row.get("generation"),
    }
}
const SELECT: &str = "SELECT id, conversation_id, name, size, sha256, written, ready, generation FROM context_hub_sources WHERE id = ?";
pub async fn metadata(pool: &SqlitePool, id: &str) -> Result<Source> {
    sqlx::query(SELECT)
        .bind(id)
        .fetch_optional(pool)
        .await?
        .map(source)
        .ok_or(AppError::NotFound("context hub source".into()))
}
fn validate(req: &StartRequest) -> Result<()> {
    if req.conversation_id.trim().is_empty()
        || req.conversation_id.len() > 512
        || req.name.is_empty()
        || req.name.len() > 255
        || req.name == "."
        || req.name == ".."
        || req
            .name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
        || req.size > SOURCE_MAX
        || req.sha256.len() != 64
        || !req
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(AppError::Validation(
            "invalid conversation, filename, size, or SHA-256".into(),
        ));
    }
    Ok(())
}
pub async fn start(pool: &SqlitePool, req: StartRequest) -> Result<Source> {
    validate(&req)?;
    let mut hash = Sha256::new();
    for part in [
        req.conversation_id.as_bytes(),
        req.name.as_bytes(),
        req.sha256.as_bytes(),
    ] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    let id = hex::encode(hash.finalize());
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // The FK cascade removes abandoned pieces with their unfinished upload.
    sqlx::query(
        "DELETE FROM context_hub_sources WHERE ready = 0 AND updated_at < unixepoch() - 86400",
    )
    .execute(&mut *tx)
    .await?;
    if let Some(row) = sqlx::query(SELECT)
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?
    {
        let existing = source(row);
        if existing.size != req.size {
            return Err(AppError::Conflict(
                "source size differs from previous request".into(),
            ));
        }
        sqlx::query("UPDATE context_hub_sources SET updated_at = unixepoch() WHERE id = ?")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(existing);
    }
    let total: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(size), 0) FROM context_hub_sources WHERE ready = 0",
    )
    .fetch_one(&mut *tx)
    .await?;
    if total + req.size as i64 > TOTAL_MAX {
        return Err(AppError::Conflict(
            "context hub storage quota exceeded".into(),
        ));
    }
    sqlx::query("INSERT INTO context_hub_sources (id, conversation_id, name, size, sha256, updated_at) VALUES (?, ?, ?, ?, ?, unixepoch())")
        .bind(&id).bind(&req.conversation_id).bind(&req.name).bind(req.size as i64).bind(&req.sha256).execute(&mut *tx).await?;
    tx.commit().await?;
    metadata(pool, &id).await
}
pub async fn write_piece(pool: &SqlitePool, id: &str, offset: u64, bytes: &[u8]) -> Result<Source> {
    if bytes.is_empty() || bytes.len() > PIECE_MAX || offset > i64::MAX as u64 {
        return Err(AppError::Validation("invalid piece size or offset".into()));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("UPDATE context_hub_sources SET updated_at = unixepoch() WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let item = sqlx::query(SELECT)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .map(source)
        .ok_or(AppError::NotFound("context hub source".into()))?;
    if offset < item.written {
        let old: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT bytes FROM context_hub_pieces WHERE source_id = ? AND offset = ?",
        )
        .bind(id)
        .bind(offset as i64)
        .fetch_optional(&mut *tx)
        .await?;
        if old.as_deref() != Some(bytes) {
            return Err(AppError::Conflict(
                "piece differs from accepted bytes".into(),
            ));
        }
    } else {
        if item.ready
            || offset != item.written
            || bytes.len() as u64 > item.size.saturating_sub(offset)
        {
            return Err(AppError::Conflict(
                "piece offset or size conflicts with source".into(),
            ));
        }
        sqlx::query("INSERT INTO context_hub_pieces (source_id, offset, bytes) VALUES (?, ?, ?)")
            .bind(id)
            .bind(offset as i64)
            .bind(bytes)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE context_hub_sources SET written = written + ? WHERE id = ?")
            .bind(bytes.len() as i64)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    metadata(pool, id).await
}
pub async fn finish(pool: &SqlitePool, id: &str) -> Result<Source> {
    // Keep an active finish from being collected as an abandoned upload.
    sqlx::query(
        "UPDATE context_hub_sources SET updated_at = unixepoch() WHERE id = ? AND ready = 0",
    )
    .bind(id)
    .execute(pool)
    .await?;
    let item = metadata(pool, id).await?;
    if item.ready {
        return Ok(item);
    }
    if item.written != item.size {
        return Err(AppError::Conflict("source is incomplete".into()));
    }
    let mut rows = sqlx::query(
        "SELECT offset, bytes FROM context_hub_pieces WHERE source_id = ? ORDER BY offset",
    )
    .bind(id)
    .fetch(pool);
    let mut digest = Sha256::new();
    let mut seen = 0u64;
    while let Some(row) = rows.try_next().await? {
        let offset: i64 = row.get("offset");
        let bytes: Vec<u8> = row.get("bytes");
        if offset as u64 != seen {
            return Err(AppError::Conflict("source pieces are incomplete".into()));
        }
        seen += bytes.len() as u64;
        digest.update(bytes);
    }
    drop(rows);
    if seen != item.size || hex::encode(digest.finalize()) != item.sha256 {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let reset = sqlx::query("UPDATE context_hub_sources SET written = 0, generation = generation + 1, updated_at = unixepoch() WHERE id = ? AND ready = 0 AND generation = ?")
            .bind(id).bind(item.generation).execute(&mut *tx).await?;
        if reset.rows_affected() != 0 {
            sqlx::query("DELETE FROM context_hub_pieces WHERE source_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        return Err(AppError::Conflict(
            "source checksum or size mismatch; retry upload".into(),
        ));
    }
    let updated = sqlx::query("UPDATE context_hub_sources SET ready = 1, updated_at = unixepoch() WHERE id = ? AND written = size AND generation = ?").bind(id).bind(item.generation).execute(pool).await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::Conflict(
            "source changed during verification; retry".into(),
        ));
    }
    metadata(pool, id).await
}
pub async fn read_piece(pool: &SqlitePool, id: &str, offset: u64) -> Result<Vec<u8>> {
    let item = metadata(pool, id).await?;
    if !item.ready {
        return Err(AppError::Conflict("source is incomplete".into()));
    }
    if offset > i64::MAX as u64 {
        return Err(AppError::NotFound("context hub source".into()));
    }
    sqlx::query_scalar("SELECT bytes FROM context_hub_pieces WHERE source_id = ? AND offset = ?")
        .bind(id)
        .bind(offset as i64)
        .fetch_optional(pool)
        .await?
        .ok_or(AppError::NotFound("context hub source".into()))
}
pub async fn read_range(
    pool: &SqlitePool,
    item: &Source,
    offset: u64,
    limit: usize,
) -> Result<Vec<u8>> {
    if !item.ready {
        return Err(AppError::Conflict("source is incomplete".into()));
    }
    if limit > PIECE_MAX || offset > item.size {
        return Err(AppError::Validation("invalid read range".into()));
    }
    let end = offset.saturating_add(limit as u64).min(item.size);
    if offset == end {
        return Ok(Vec::new());
    }
    // Start at the piece containing the first requested byte. Later pages of a large
    // attachment should not have to revisit all of its earlier pieces.
    let mut rows = sqlx::query(
        "SELECT offset, bytes FROM context_hub_pieces WHERE source_id = ?1
         AND offset >= (SELECT MAX(offset) FROM context_hub_pieces WHERE source_id = ?1 AND offset <= ?2)
         AND offset < ?3 ORDER BY offset",
    )
    .bind(&item.id)
    .bind(offset as i64)
    .bind(end as i64)
    .fetch(pool);
    let mut out = Vec::with_capacity((end - offset) as usize);
    while let Some(row) = rows.try_next().await? {
        let start = row.get::<i64, _>("offset") as u64;
        let bytes: Vec<u8> = row.get("bytes");
        let a = offset.saturating_sub(start) as usize;
        let b = (end - start).min(bytes.len() as u64) as usize;
        out.extend_from_slice(&bytes[a..b]);
    }
    if out.len() != (end - offset) as usize {
        return Err(AppError::Conflict("source pieces are incomplete".into()));
    }
    Ok(out)
}

/// Reads all bytes of a ready Context Hub source, refusing sources larger than `max_bytes`.
pub async fn read_all_bounded(pool: &SqlitePool, item: &Source, max_bytes: u64) -> Result<Vec<u8>> {
    if !item.ready {
        return Err(AppError::Conflict("source is incomplete".into()));
    }
    if item.size > max_bytes {
        return Err(AppError::Validation(format!(
            "source exceeds maximum supported size ({max_bytes} bytes)"
        )));
    }
    let mut out = Vec::with_capacity(item.size as usize);
    let mut offset = 0u64;
    while offset < item.size {
        let chunk = read_range(pool, item, offset, PIECE_MAX).await?;
        if chunk.is_empty() {
            return Err(AppError::Conflict("source pieces are incomplete".into()));
        }
        offset = offset.saturating_add(chunk.len() as u64);
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
