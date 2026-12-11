//! The security log: an append-only record of control-plane changes and of what bots reach on
//! the network. Each row holds the hash of the row before it, so editing or removing a row breaks
//! the chain, which [`verify`] reports. Detail never holds secret values: a configuration change
//! names the keys that changed, not what they hold.
use serde::Serialize;
use serde_json::Value;
use sqlx::{Row, SqlitePool};

use crate::{digest::sha256_null_delimited, Result};

/// Who made the change, when the code that records it knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Operator,
    Bot,
    /// The server itself, or a change it noticed without knowing who made it.
    System,
}

impl ActorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::Bot => "bot",
            Self::System => "system",
        }
    }
}

/// One event to append.
#[derive(Debug, Clone)]
pub struct NewEvent {
    pub actor_kind: ActorKind,
    pub actor_id: String,
    /// What happened, as a short snake_case name (`config_changed`, `egress_new_host`).
    pub kind: String,
    /// What it happened to: a file, a bot, a host.
    pub subject: String,
    pub detail: Value,
}

impl NewEvent {
    /// An event the server records about something it noticed.
    pub fn system(kind: &str, subject: &str, detail: Value) -> Self {
        Self {
            actor_kind: ActorKind::System,
            actor_id: String::new(),
            kind: kind.to_owned(),
            subject: subject.to_owned(),
            detail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub seq: i64,
    pub at: String,
    pub actor_kind: String,
    pub actor_id: String,
    pub kind: String,
    pub subject: String,
    pub detail: Value,
}

/// The chain is extended by one writer at a time: two appends that read the same last hash would
/// fork it.
static APPEND: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn row_hash(
    prev: &str,
    at: &str,
    actor_kind: &str,
    actor_id: &str,
    kind: &str,
    subject: &str,
    detail: &str,
) -> String {
    sha256_null_delimited(&[prev, at, actor_kind, actor_id, kind, subject, detail])
}

/// Appends `event` and returns its sequence number.
pub async fn record(pool: &SqlitePool, event: NewEvent) -> Result<i64> {
    let _one_writer = APPEND.lock().await;
    let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let detail = event.detail.to_string();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let prev: String =
        sqlx::query_scalar("SELECT hash FROM security_log ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_default();
    let hash = row_hash(
        &prev,
        &at,
        event.actor_kind.as_str(),
        &event.actor_id,
        &event.kind,
        &event.subject,
        &detail,
    );
    let seq = sqlx::query(
        "INSERT INTO security_log (at, actor_kind, actor_id, kind, subject, detail, prev_hash, hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&at)
    .bind(event.actor_kind.as_str())
    .bind(&event.actor_id)
    .bind(&event.kind)
    .bind(&event.subject)
    .bind(&detail)
    .bind(&prev)
    .bind(&hash)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    tx.commit().await?;
    Ok(seq)
}

/// Appends `event`, logging instead of failing: recording must never stop the work it records.
pub async fn record_or_warn(pool: &SqlitePool, event: NewEvent) {
    let kind = event.kind.clone();
    if let Err(error) = record(pool, event).await {
        tracing::warn!(%error, kind, "could not append to the security log");
    }
}

/// Events newest first, before `before` (a sequence number) when given, optionally of one kind.
pub async fn list(
    pool: &SqlitePool,
    kind: Option<&str>,
    before: Option<i64>,
    limit: u32,
) -> Result<Vec<Event>> {
    let rows = sqlx::query(
        "SELECT seq, at, actor_kind, actor_id, kind, subject, detail FROM security_log \
         WHERE (?1 IS NULL OR kind = ?1) AND (?2 IS NULL OR seq < ?2) \
         ORDER BY seq DESC LIMIT ?3",
    )
    .bind(kind)
    .bind(before)
    .bind(i64::from(limit.clamp(1, 500)))
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            let detail: String = row.try_get("detail")?;
            Ok(Event {
                seq: row.try_get("seq")?,
                at: row.try_get("at")?,
                actor_kind: row.try_get("actor_kind")?,
                actor_id: row.try_get("actor_id")?,
                kind: row.try_get("kind")?,
                subject: row.try_get("subject")?,
                detail: serde_json::from_str(&detail).unwrap_or(Value::String(detail)),
            })
        })
        .collect()
}

/// What [`verify`] found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    pub rows: i64,
    /// The first row whose hash or link to the row before it does not hold.
    pub broken_at: Option<i64>,
}

/// Recomputes every row's hash and its link to the row before it, oldest first.
pub async fn verify(pool: &SqlitePool) -> Result<Verification> {
    let rows = sqlx::query(
        "SELECT seq, at, actor_kind, actor_id, kind, subject, detail, prev_hash, hash \
         FROM security_log ORDER BY seq",
    )
    .fetch_all(pool)
    .await?;
    let mut prev = String::new();
    for row in &rows {
        let seq: i64 = row.try_get("seq")?;
        let stored_prev: String = row.try_get("prev_hash")?;
        let stored: String = row.try_get("hash")?;
        let expected = row_hash(
            &stored_prev,
            row.try_get("at")?,
            row.try_get("actor_kind")?,
            row.try_get("actor_id")?,
            row.try_get("kind")?,
            row.try_get("subject")?,
            row.try_get("detail")?,
        );
        if stored_prev != prev || stored != expected {
            return Ok(Verification {
                rows: rows.len() as i64,
                broken_at: Some(seq),
            });
        }
        prev = stored;
    }
    Ok(Verification {
        rows: rows.len() as i64,
        broken_at: None,
    })
}

#[cfg(test)]
#[path = "security_log_tests.rs"]
mod tests;
