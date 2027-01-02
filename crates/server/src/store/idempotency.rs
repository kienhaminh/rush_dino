//! SQLite-backed `Idempotency-Key` store for deduplicating retried mutating HTTP requests.
use rushdino_common::{AppError, Result};
use sqlx::{Row, SqlitePool};

use crate::constants::{IDEMPOTENCY_STALE_LOCK_SECS, IDEMPOTENCY_TTL_SECS};

const STATUS_IN_PROGRESS: &str = "in_progress";
const STATUS_COMPLETED: &str = "completed";
const PRUNE_BATCH_SIZE: i64 = 64;

/// Cached HTTP response returned when a completed `Idempotency-Key` is replayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResponse {
    pub status_code: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// Outcome of attempting to claim an `Idempotency-Key` for execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeginOutcome {
    /// Caller owns the execution lock and must call [`IdempotencyStore::complete`] or
    /// [`IdempotencyStore::release`].
    Acquired,
    /// A previous request with the same key and fingerprint already finished.
    Replayed(StoredResponse),
    /// Another request with the same key and fingerprint is currently executing.
    InProgress,
    /// The key was already used for a different method, path, or body fingerprint.
    Conflict,
}

/// Persistent SQLite store for HTTP `Idempotency-Key` locks and cached responses.
#[derive(Clone)]
pub struct IdempotencyStore {
    pool: SqlitePool,
    ttl_secs: i64,
    stale_lock_secs: i64,
}

impl IdempotencyStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            ttl_secs: IDEMPOTENCY_TTL_SECS,
            stale_lock_secs: IDEMPOTENCY_STALE_LOCK_SECS,
        }
    }

    /// Atomically claims `key` for `fingerprint`, replays a completed response, or reports
    /// an in-flight / payload-mismatch conflict.
    pub async fn begin(&self, key: &str, fingerprint: &str, now_secs: i64) -> Result<BeginOutcome> {
        let stale_before = now_secs - self.stale_lock_secs;
        let expires_at = now_secs + self.ttl_secs;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| AppError::Agent(format!("idempotency tx begin failed: {e}")))?;

        // Reclaim expired entries or crash-abandoned in-progress locks for this exact key.
        sqlx::query(
            "DELETE FROM idempotency_keys
             WHERE key = ? AND (expires_at <= ? OR (status = ? AND updated_at <= ?))",
        )
        .bind(key)
        .bind(now_secs)
        .bind(STATUS_IN_PROGRESS)
        .bind(stale_before)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Agent(format!("idempotency cleanup failed: {e}")))?;

        let inserted = sqlx::query(
            "INSERT INTO idempotency_keys
                (key, fingerprint, status, status_code, content_type, response_body, created_at, updated_at, expires_at)
             VALUES (?, ?, ?, NULL, NULL, NULL, ?, ?, ?)
             ON CONFLICT(key) DO NOTHING",
        )
        .bind(key)
        .bind(fingerprint)
        .bind(STATUS_IN_PROGRESS)
        .bind(now_secs)
        .bind(now_secs)
        .bind(expires_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Agent(format!("idempotency insert failed: {e}")))?;

        if inserted.rows_affected() == 1 {
            tx.commit()
                .await
                .map_err(|e| AppError::Agent(format!("idempotency tx commit failed: {e}")))?;
            return Ok(BeginOutcome::Acquired);
        }

        let existing = sqlx::query(
            "SELECT fingerprint, status, status_code, content_type, response_body
             FROM idempotency_keys
             WHERE key = ?",
        )
        .bind(key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| AppError::Agent(format!("idempotency lookup failed: {e}")))?;

        tx.commit()
            .await
            .map_err(|e| AppError::Agent(format!("idempotency tx commit failed: {e}")))?;

        let Some(row) = existing else {
            return Ok(BeginOutcome::InProgress);
        };
        let stored_fp: String = row.get("fingerprint");
        if stored_fp != fingerprint {
            return Ok(BeginOutcome::Conflict);
        }
        let status: String = row.get("status");
        if status == STATUS_COMPLETED {
            let status_code: i64 = row.get::<Option<i64>, _>("status_code").unwrap_or(200);
            let content_type: Option<String> = row.get("content_type");
            let body: Vec<u8> = row
                .get::<Option<Vec<u8>>, _>("response_body")
                .unwrap_or_default();
            return Ok(BeginOutcome::Replayed(StoredResponse {
                status_code: u16::try_from(status_code).unwrap_or(200),
                content_type,
                body,
            }));
        }
        Ok(BeginOutcome::InProgress)
    }

    /// Marks an acquired `Idempotency-Key` as completed and stores its response for replay.
    pub async fn complete(
        &self,
        key: &str,
        fingerprint: &str,
        response: &StoredResponse,
        now_secs: i64,
    ) -> Result<()> {
        let expires_at = now_secs + self.ttl_secs;
        sqlx::query(
            "UPDATE idempotency_keys
             SET status = ?, status_code = ?, content_type = ?, response_body = ?, updated_at = ?, expires_at = ?
             WHERE key = ? AND fingerprint = ?",
        )
        .bind(STATUS_COMPLETED)
        .bind(i64::from(response.status_code))
        .bind(response.content_type.as_deref())
        .bind(response.body.as_slice())
        .bind(now_secs)
        .bind(expires_at)
        .bind(key)
        .bind(fingerprint)
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Agent(format!("idempotency complete failed: {e}")))?;

        // Best-effort bounded pruning of expired rows so the table stays small.
        let _ = sqlx::query(
            "DELETE FROM idempotency_keys
             WHERE key IN (
                 SELECT key FROM idempotency_keys WHERE expires_at <= ? LIMIT ?
             )",
        )
        .bind(now_secs)
        .bind(PRUNE_BATCH_SIZE)
        .execute(&self.pool)
        .await;

        Ok(())
    }

    /// Releases an in-progress lock (used on `5xx` errors, streaming/oversized responses, or
    /// cancelled handlers) so the client can safely retry with the same key.
    pub async fn release(&self, key: &str, fingerprint: &str) -> Result<()> {
        sqlx::query(
            "DELETE FROM idempotency_keys
             WHERE key = ? AND fingerprint = ? AND status = ?",
        )
        .bind(key)
        .bind(fingerprint)
        .bind(STATUS_IN_PROGRESS)
        .execute(&self.pool)
        .await
        .map_err(|e| AppError::Agent(format!("idempotency release failed: {e}")))?;
        Ok(())
    }
}
