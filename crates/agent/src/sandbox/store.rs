//! SQLite persistence for sandbox grants, git checkpoints, and pending operator approvals.

use std::str::FromStr;

use chrono::{Duration, Utc};
use rushdino_common::{AppError, Result, db};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool, sqlite::SqliteRow};
use uuid::Uuid;

use super::policy::SandboxPolicy;
use crate::constants::{
    SANDBOX_CHECKPOINT_DEFAULT_LIMIT, SANDBOX_CHECKPOINT_MAX_LIMIT, SANDBOX_PENDING_TTL_SECS,
};

/// Kind of sandbox grant or pending approval target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantKind {
    Path,
    Host,
}

impl GrantKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Host => "host",
        }
    }
}

impl FromStr for GrantKind {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "path" => Ok(Self::Path),
            "host" => Ok(Self::Host),
            other => Err(AppError::Validation(format!(
                "invalid grant kind '{other}' (expected 'path' or 'host')"
            ))),
        }
    }
}

/// Who issued a persisted sandbox grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantSource {
    Operator,
    Reviewer,
    Learned,
}

impl GrantSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::Reviewer => "reviewer",
            Self::Learned => "learned",
        }
    }
}

impl FromStr for GrantSource {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "operator" => Ok(Self::Operator),
            "reviewer" => Ok(Self::Reviewer),
            "learned" => Ok(Self::Learned),
            other => Err(AppError::Validation(format!(
                "invalid grant source '{other}'"
            ))),
        }
    }
}

/// A persisted path or host grant for one bot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxGrant {
    pub bot_id: String,
    pub kind: GrantKind,
    pub value: String,
    pub granted_by: GrantSource,
    pub reason: String,
    pub created_at: String,
}

/// Input to create or update a persisted sandbox grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGrant {
    pub bot_id: String,
    pub kind: GrantKind,
    pub value: String,
    pub granted_by: GrantSource,
    pub reason: String,
}

/// Persisted pre-write git checkpoint record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxCheckpoint {
    pub id: String,
    pub run_id: String,
    pub bot_id: String,
    pub repo: String,
    pub snapshot_ref: String,
    pub head_before: Option<String>,
    pub untracked: Vec<String>,
    pub created_at: String,
    pub restored_at: Option<String>,
}

/// Lifecycle state of a pending approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingStatus {
    Pending,
    ApprovedOnce,
    ApprovedAlways,
    Denied,
    Expired,
}

impl PendingStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::ApprovedOnce => "approved_once",
            Self::ApprovedAlways => "approved_always",
            Self::Denied => "denied",
            Self::Expired => "expired",
        }
    }
}

impl FromStr for PendingStatus {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Ok(Self::Pending),
            "approved_once" => Ok(Self::ApprovedOnce),
            "approved_always" => Ok(Self::ApprovedAlways),
            "denied" => Ok(Self::Denied),
            "expired" => Ok(Self::Expired),
            other => Err(AppError::Validation(format!(
                "invalid pending status '{other}'"
            ))),
        }
    }
}

/// Operator resolution choice for a pending sandbox approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingDecision {
    Once,
    Always,
    Deny,
}

impl PendingDecision {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Always => "always",
            Self::Deny => "deny",
        }
    }
}

impl FromStr for PendingDecision {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "once" => Ok(Self::Once),
            "always" => Ok(Self::Always),
            "deny" => Ok(Self::Deny),
            other => Err(AppError::Validation(format!(
                "invalid pending decision '{other}' (expected 'once', 'always', or 'deny')"
            ))),
        }
    }
}

/// A Zone 2 write or network request awaiting Operator approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxPending {
    pub id: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub kind: GrantKind,
    pub value: String,
    pub reason: String,
    pub status: PendingStatus,
    pub created_at: String,
    pub expires_at: String,
}

/// Input to record a Zone 2 pending approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPending {
    pub bot_id: String,
    pub conversation_id: String,
    pub kind: GrantKind,
    pub value: String,
    pub reason: String,
}

/// Outcome of resolving a pending approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPending {
    pub id: String,
    pub decision: PendingDecision,
    pub status: PendingStatus,
    pub bot_id: String,
    pub kind: GrantKind,
    pub value: String,
}

/// SQLite-backed store for sandbox grants, checkpoints, and pending approval requests.
#[derive(Clone)]
pub struct SandboxStore {
    pool: SqlitePool,
}

impl SandboxStore {
    pub async fn connect(url: &str) -> Result<Self> {
        let pool = db::open_pool(url).await?;
        Self::from_pool(pool).await
    }

    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    /// Lists persisted grants, optionally filtered to one `bot_id`.
    pub async fn list_grants(&self, bot_id: Option<&str>) -> Result<Vec<SandboxGrant>> {
        let rows = match bot_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(bot) => {
                sqlx::query(
                    "SELECT bot_id, kind, value, granted_by, reason, created_at
                     FROM sandbox_grants
                     WHERE bot_id = ?1
                     ORDER BY created_at DESC, kind ASC, value ASC",
                )
                .bind(bot)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT bot_id, kind, value, granted_by, reason, created_at
                     FROM sandbox_grants
                     ORDER BY created_at DESC, bot_id ASC, kind ASC, value ASC",
                )
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.into_iter().map(row_to_grant).collect()
    }

    /// Inserts or updates a grant after verifying the target is NOT Zone 0 or a private IP.
    pub async fn upsert_grant(
        &self,
        new: NewGrant,
        policy: &SandboxPolicy,
    ) -> Result<SandboxGrant> {
        let bot_id = new.bot_id.trim();
        if bot_id.is_empty() {
            return Err(AppError::Validation("bot_id must not be empty".into()));
        }
        let normalized_value = policy
            .validate_grantable(new.kind, &new.value)
            .map_err(|msg| AppError::forbidden("sandbox_zone0_forbidden", msg))?;
        let reason = new.reason.trim().to_owned();
        let now = Utc::now().to_rfc3339();

        sqlx::query(
            "INSERT INTO sandbox_grants (bot_id, kind, value, granted_by, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(bot_id, kind, value) DO UPDATE SET
                 granted_by = excluded.granted_by,
                 reason = excluded.reason,
                 created_at = excluded.created_at",
        )
        .bind(bot_id)
        .bind(new.kind.as_str())
        .bind(&normalized_value)
        .bind(new.granted_by.as_str())
        .bind(&reason)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        Ok(SandboxGrant {
            bot_id: bot_id.to_owned(),
            kind: new.kind,
            value: normalized_value,
            granted_by: new.granted_by,
            reason,
            created_at: now,
        })
    }

    /// Deletes a persisted grant. Returns `true` if a row was removed.
    pub async fn delete_grant(&self, bot_id: &str, kind: GrantKind, value: &str) -> Result<bool> {
        let res = sqlx::query(
            "DELETE FROM sandbox_grants WHERE bot_id = ?1 AND kind = ?2 AND value = ?3",
        )
        .bind(bot_id.trim())
        .bind(kind.as_str())
        .bind(value.trim())
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Lists git checkpoints ordered newest first.
    pub async fn list_checkpoints(&self, limit: usize) -> Result<Vec<SandboxCheckpoint>> {
        let clamped = if limit == 0 {
            SANDBOX_CHECKPOINT_DEFAULT_LIMIT
        } else {
            limit.min(SANDBOX_CHECKPOINT_MAX_LIMIT)
        };
        let rows = sqlx::query(
            "SELECT id, run_id, bot_id, repo, snapshot_ref, head_before, untracked_json, created_at, restored_at
             FROM sandbox_checkpoints
             ORDER BY created_at DESC
             LIMIT ?1",
        )
        .bind(i64::try_from(clamped).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_to_checkpoint).collect()
    }

    pub async fn get_checkpoint(&self, id: &str) -> Result<Option<SandboxCheckpoint>> {
        let row = sqlx::query(
            "SELECT id, run_id, bot_id, repo, snapshot_ref, head_before, untracked_json, created_at, restored_at
             FROM sandbox_checkpoints
             WHERE id = ?1",
        )
        .bind(id.trim())
        .fetch_optional(&self.pool)
        .await?;
        row.map(row_to_checkpoint).transpose()
    }

    pub(crate) async fn find_checkpoint_for_run_repo(
        &self,
        run_id: &str,
        repo: &str,
    ) -> Result<Option<SandboxCheckpoint>> {
        let row = sqlx::query(
            "SELECT id, run_id, bot_id, repo, snapshot_ref, head_before, untracked_json, created_at, restored_at
             FROM sandbox_checkpoints
             WHERE run_id = ?1 AND repo = ?2",
        )
        .bind(run_id.trim())
        .bind(repo.trim())
        .fetch_optional(&self.pool)
        .await?;
        row.map(row_to_checkpoint).transpose()
    }

    pub(crate) async fn insert_checkpoint(&self, cp: &SandboxCheckpoint) -> Result<()> {
        let untracked_json =
            serde_json::to_string(&cp.untracked).unwrap_or_else(|_| "[]".to_owned());
        sqlx::query(
            "INSERT OR IGNORE INTO sandbox_checkpoints
             (id, run_id, bot_id, repo, snapshot_ref, head_before, untracked_json, created_at, restored_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .bind(&cp.id)
        .bind(&cp.run_id)
        .bind(&cp.bot_id)
        .bind(&cp.repo)
        .bind(&cp.snapshot_ref)
        .bind(&cp.head_before)
        .bind(&untracked_json)
        .bind(&cp.created_at)
        .bind(&cp.restored_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn mark_checkpoint_restored(
        &self,
        id: &str,
        restored_at: &str,
    ) -> Result<bool> {
        let res = sqlx::query("UPDATE sandbox_checkpoints SET restored_at = ?1 WHERE id = ?2")
            .bind(restored_at)
            .bind(id.trim())
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Lists active (`status = 'pending'` and not expired) approval requests, newest first.
    pub async fn list_pending(&self, bot_id: Option<&str>) -> Result<Vec<SandboxPending>> {
        let now = Utc::now().to_rfc3339();
        // Expire stale pending entries before listing.
        sqlx::query(
            "UPDATE sandbox_pending SET status = 'expired'
             WHERE status = 'pending' AND expires_at <= ?1",
        )
        .bind(&now)
        .execute(&self.pool)
        .await?;

        let rows = match bot_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(bot) => {
                sqlx::query(
                    "SELECT id, bot_id, conversation_id, kind, value, reason, status, created_at, expires_at
                     FROM sandbox_pending
                     WHERE status = 'pending' AND bot_id = ?1
                     ORDER BY created_at DESC",
                )
                .bind(bot)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT id, bot_id, conversation_id, kind, value, reason, status, created_at, expires_at
                     FROM sandbox_pending
                     WHERE status = 'pending'
                     ORDER BY created_at DESC",
                )
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.into_iter().map(row_to_pending).collect()
    }

    /// Records a Zone 2 pending approval after validating the target is NOT Zone 0 or private IP.
    /// Deduplicates against an already-active pending entry for the same `(bot_id, kind, value)`.
    pub async fn record_pending(
        &self,
        new: NewPending,
        policy: &SandboxPolicy,
    ) -> Result<SandboxPending> {
        let bot_id = new.bot_id.trim();
        if bot_id.is_empty() {
            return Err(AppError::Validation("bot_id must not be empty".into()));
        }
        let normalized_value = policy
            .validate_grantable(new.kind, &new.value)
            .map_err(|msg| AppError::forbidden("sandbox_zone0_forbidden", msg))?;

        let now = Utc::now();
        let now_s = now.to_rfc3339();
        let expires_s = (now + Duration::seconds(SANDBOX_PENDING_TTL_SECS)).to_rfc3339();

        let existing = sqlx::query(
            "SELECT id, bot_id, conversation_id, kind, value, reason, status, created_at, expires_at
             FROM sandbox_pending
             WHERE bot_id = ?1 AND kind = ?2 AND value = ?3 AND status = 'pending' AND expires_at > ?4
             ORDER BY created_at DESC
             LIMIT 1",
        )
        .bind(bot_id)
        .bind(new.kind.as_str())
        .bind(&normalized_value)
        .bind(&now_s)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(row) = existing {
            return row_to_pending(row);
        }

        let id = Uuid::new_v4().to_string();
        let conversation_id = new.conversation_id.trim().to_owned();
        let reason = new.reason.trim().to_owned();

        sqlx::query(
            "INSERT INTO sandbox_pending
             (id, bot_id, conversation_id, kind, value, reason, status, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8)",
        )
        .bind(&id)
        .bind(bot_id)
        .bind(&conversation_id)
        .bind(new.kind.as_str())
        .bind(&normalized_value)
        .bind(&reason)
        .bind(&now_s)
        .bind(&expires_s)
        .execute(&self.pool)
        .await?;

        Ok(SandboxPending {
            id,
            bot_id: bot_id.to_owned(),
            conversation_id,
            kind: new.kind,
            value: normalized_value,
            reason,
            status: PendingStatus::Pending,
            created_at: now_s,
            expires_at: expires_s,
        })
    }

    /// Resolves a pending approval (`once`, `always`, or `deny`) atomically.
    pub async fn resolve_pending(
        &self,
        id: &str,
        decision: PendingDecision,
        policy: &SandboxPolicy,
    ) -> Result<ResolvedPending> {
        let (resolved, _) = self
            .resolve_pending_with_conversation(id, decision, policy)
            .await?;
        Ok(resolved)
    }

    pub(crate) async fn resolve_pending_with_conversation(
        &self,
        id: &str,
        decision: PendingDecision,
        policy: &SandboxPolicy,
    ) -> Result<(ResolvedPending, String)> {
        enum TxOutcome {
            Resolved(ResolvedPending, String),
            Expired(String),
        }

        let id_trimmed = id.trim();
        let mut conn = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;

        let result: Result<TxOutcome> = async {
            let row = sqlx::query(
                "SELECT id, bot_id, conversation_id, kind, value, reason, status, created_at, expires_at
                 FROM sandbox_pending
                 WHERE id = ?1",
            )
            .bind(id_trimmed)
            .fetch_optional(&mut *conn)
            .await?;

            let Some(row) = row else {
                return Err(AppError::NotFound(format!(
                    "sandbox pending request '{id_trimmed}' not found"
                )));
            };
            let pending = row_to_pending(row)?;
            if pending.status != PendingStatus::Pending {
                return Err(AppError::Conflict(format!(
                    "pending request '{}' is already {}",
                    pending.id,
                    pending.status.as_str()
                )));
            }

            let now_s = Utc::now().to_rfc3339();
            if pending.expires_at <= now_s {
                sqlx::query("UPDATE sandbox_pending SET status = 'expired' WHERE id = ?1")
                    .bind(&pending.id)
                    .execute(&mut *conn)
                    .await?;
                return Ok(TxOutcome::Expired(pending.id));
            }

            let new_status = match decision {
                PendingDecision::Once => PendingStatus::ApprovedOnce,
                PendingDecision::Always => {
                    // Re-verify Zone 0 invariant before persisting into sandbox_grants.
                    let normalized = policy
                        .validate_grantable(pending.kind, &pending.value)
                        .map_err(|msg| AppError::forbidden("sandbox_zone0_forbidden", msg))?;
                    sqlx::query(
                        "INSERT INTO sandbox_grants (bot_id, kind, value, granted_by, reason, created_at)
                         VALUES (?1, ?2, ?3, 'operator', ?4, ?5)
                         ON CONFLICT(bot_id, kind, value) DO UPDATE SET
                             granted_by = 'operator',
                             reason = excluded.reason,
                             created_at = excluded.created_at",
                    )
                    .bind(&pending.bot_id)
                    .bind(pending.kind.as_str())
                    .bind(&normalized)
                    .bind(&pending.reason)
                    .bind(&now_s)
                    .execute(&mut *conn)
                    .await?;
                    PendingStatus::ApprovedAlways
                }
                PendingDecision::Deny => PendingStatus::Denied,
            };

            sqlx::query("UPDATE sandbox_pending SET status = ?1 WHERE id = ?2")
                .bind(new_status.as_str())
                .bind(&pending.id)
                .execute(&mut *conn)
                .await?;

            Ok(TxOutcome::Resolved(
                ResolvedPending {
                    id: pending.id,
                    decision,
                    status: new_status,
                    bot_id: pending.bot_id,
                    kind: pending.kind,
                    value: pending.value,
                },
                pending.conversation_id,
            ))
        }
        .await;

        match result {
            Ok(TxOutcome::Resolved(resolved, conv_id)) => {
                sqlx::query("COMMIT").execute(&mut *conn).await?;
                Ok((resolved, conv_id))
            }
            Ok(TxOutcome::Expired(expired_id)) => {
                sqlx::query("COMMIT").execute(&mut *conn).await?;
                Err(AppError::Conflict(format!(
                    "pending request '{expired_id}' has expired"
                )))
            }
            Err(err) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                Err(err)
            }
        }
    }
}

fn row_to_grant(row: SqliteRow) -> Result<SandboxGrant> {
    let kind_raw: String = row.try_get("kind")?;
    let granted_by_raw: String = row.try_get("granted_by")?;
    Ok(SandboxGrant {
        bot_id: row.try_get("bot_id")?,
        kind: GrantKind::from_str(&kind_raw)?,
        value: row.try_get("value")?,
        granted_by: GrantSource::from_str(&granted_by_raw)?,
        reason: row.try_get("reason")?,
        created_at: row.try_get("created_at")?,
    })
}

fn row_to_checkpoint(row: SqliteRow) -> Result<SandboxCheckpoint> {
    let untracked_raw: String = row.try_get("untracked_json")?;
    let untracked: Vec<String> = serde_json::from_str(&untracked_raw).unwrap_or_default();
    Ok(SandboxCheckpoint {
        id: row.try_get("id")?,
        run_id: row.try_get("run_id")?,
        bot_id: row.try_get("bot_id")?,
        repo: row.try_get("repo")?,
        snapshot_ref: row.try_get("snapshot_ref")?,
        head_before: row.try_get("head_before")?,
        untracked,
        created_at: row.try_get("created_at")?,
        restored_at: row.try_get("restored_at")?,
    })
}

fn row_to_pending(row: SqliteRow) -> Result<SandboxPending> {
    let kind_raw: String = row.try_get("kind")?;
    let status_raw: String = row.try_get("status")?;
    Ok(SandboxPending {
        id: row.try_get("id")?,
        bot_id: row.try_get("bot_id")?,
        conversation_id: row.try_get("conversation_id")?,
        kind: GrantKind::from_str(&kind_raw)?,
        value: row.try_get("value")?,
        reason: row.try_get("reason")?,
        status: PendingStatus::from_str(&status_raw)?,
        created_at: row.try_get("created_at")?,
        expires_at: row.try_get("expires_at")?,
    })
}
