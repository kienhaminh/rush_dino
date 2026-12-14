use std::{
    collections::HashMap,
    sync::atomic::{AtomicU32, Ordering},
};

use chrono::Utc;
use rushdino_common::Result;
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

pub const AUTO_PAUSED_FAILURES: &str = "auto_paused_failures";
/// The sandbox refused the bot's requests to widen it several times in a row.
pub const AUTO_PAUSED_BOUNDARY: &str = "auto_paused_boundary";
const MAX_FAILING_RUN_IDS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Agent,
}

impl ItemKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ItemHealth {
    pub consecutive_failures: u32,
    pub failing_run_ids: Vec<String>,
    pub paused_reason: Option<String>,
    pub paused_at: Option<String>,
}

impl ItemHealth {
    pub fn paused(&self) -> bool {
        self.paused_reason.is_some()
    }
}

/// Consecutive-failure counters; an item at the threshold is paused until resumed.
pub struct AutoPause {
    pool: SqlitePool,
    threshold: AtomicU32,
}

impl AutoPause {
    pub fn new(pool: SqlitePool, threshold: u32) -> Self {
        Self {
            pool,
            threshold: AtomicU32::new(threshold),
        }
    }

    pub fn threshold(&self) -> u32 {
        self.threshold.load(Ordering::Relaxed)
    }

    /// Zero disables auto-pause.
    pub fn set_threshold(&self, threshold: u32) {
        self.threshold.store(threshold, Ordering::Relaxed);
    }

    /// Returns true when this failure paused the item.
    pub async fn record_failure(&self, kind: ItemKind, id: &str, run_id: &str) -> Result<bool> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = sqlx::query("SELECT consecutive_failures, failing_run_ids, paused_reason, paused_at FROM auto_pause WHERE item_kind = ? AND item_id = ?")
            .bind(kind.as_str())
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .map(|row| health_of(&row))
            .unwrap_or_default();
        let mut runs = current.failing_run_ids;
        runs.push(run_id.to_owned());
        if runs.len() > MAX_FAILING_RUN_IDS {
            runs.drain(..runs.len() - MAX_FAILING_RUN_IDS);
        }
        let failures = current.consecutive_failures.saturating_add(1);
        let threshold = self.threshold.load(Ordering::Relaxed);
        let pause = current.paused_reason.is_none() && threshold > 0 && failures >= threshold;
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO auto_pause (item_kind, item_id, consecutive_failures, failing_run_ids, paused_reason, paused_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(item_kind, item_id) DO UPDATE SET consecutive_failures = ?3, failing_run_ids = ?4, \
             paused_reason = COALESCE(paused_reason, ?5), paused_at = COALESCE(paused_at, ?6), updated_at = ?7",
        )
        .bind(kind.as_str())
        .bind(id)
        .bind(i64::from(failures))
        .bind(serde_json::to_string(&runs).unwrap_or_else(|_| "[]".into()))
        .bind(pause.then_some(AUTO_PAUSED_FAILURES))
        .bind(pause.then(|| now.clone()))
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        if pause {
            let attribution = match kind {
                ItemKind::Agent => crate::tracing::Attribution {
                    agent_id: Some(id.to_owned()),
                    ..Default::default()
                },
            };
            crate::tracing::control::record(
                &mut *tx,
                crate::tracing::control::ControlSpan {
                    name: "auto_paused",
                    reason: AUTO_PAUSED_FAILURES,
                    parent: None,
                    attribution,
                    attributes: serde_json::json!({
                        "itemKind": kind.as_str(),
                        "itemId": id,
                        "consecutiveFailures": failures,
                        "failingRunIds": runs,
                    }),
                },
            )
            .await?;
        }
        tx.commit().await?;
        if pause {
            tracing::warn!(
                kind = kind.as_str(),
                id,
                failures,
                "auto-paused after consecutive failures"
            );
        }
        Ok(pause)
    }

    /// Pauses an item now, for `reason`, until the operator resumes it; an item already
    /// paused keeps its first reason.
    pub async fn pause_now(
        pool: &SqlitePool,
        kind: ItemKind,
        id: &str,
        reason: &str,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO auto_pause (item_kind, item_id, consecutive_failures, failing_run_ids, paused_reason, paused_at, updated_at) \
             VALUES (?1, ?2, 0, '[]', ?3, ?4, ?4) \
             ON CONFLICT(item_kind, item_id) DO UPDATE SET \
             paused_reason = COALESCE(paused_reason, ?3), paused_at = COALESCE(paused_at, ?4), updated_at = ?4",
        )
        .bind(kind.as_str())
        .bind(id)
        .bind(reason)
        .bind(&now)
        .execute(pool)
        .await?;
        tracing::warn!(kind = kind.as_str(), id, reason, "paused");
        Ok(())
    }

    pub async fn record_success(&self, kind: ItemKind, id: &str) -> Result<()> {
        sqlx::query(
            "DELETE FROM auto_pause WHERE item_kind = ? AND item_id = ? AND paused_reason IS NULL",
        )
        .bind(kind.as_str())
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Resuming an item clears its pause and its counter.
    pub async fn reset(&self, kind: ItemKind, id: &str) -> Result<()> {
        Self::clear(&self.pool, kind, id).await
    }

    pub async fn clear<'a>(
        pool: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
        kind: ItemKind,
        id: &str,
    ) -> Result<()> {
        sqlx::query("DELETE FROM auto_pause WHERE item_kind = ? AND item_id = ?")
            .bind(kind.as_str())
            .bind(id)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub async fn health(&self, kind: ItemKind, id: &str) -> Result<ItemHealth> {
        Ok(sqlx::query("SELECT consecutive_failures, failing_run_ids, paused_reason, paused_at FROM auto_pause WHERE item_kind = ? AND item_id = ?")
            .bind(kind.as_str())
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .map(|row| health_of(&row))
            .unwrap_or_default())
    }

    pub async fn health_map(&self, kind: ItemKind) -> Result<HashMap<String, ItemHealth>> {
        Ok(sqlx::query("SELECT item_id, consecutive_failures, failing_run_ids, paused_reason, paused_at FROM auto_pause WHERE item_kind = ?")
            .bind(kind.as_str())
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|row| (row.get("item_id"), health_of(&row)))
            .collect())
    }

    pub async fn is_paused(&self, kind: ItemKind, id: &str) -> Result<bool> {
        Ok(self.health(kind, id).await?.paused())
    }
}

/// Reads the `auto_pause` columns; NULLs from a LEFT JOIN yield a healthy item.
fn health_of(row: &SqliteRow) -> ItemHealth {
    ItemHealth {
        consecutive_failures: row
            .get::<Option<i64>, _>("consecutive_failures")
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        failing_run_ids: row
            .get::<Option<String>, _>("failing_run_ids")
            .and_then(|ids| serde_json::from_str(&ids).ok())
            .unwrap_or_default(),
        paused_reason: row.get("paused_reason"),
        paused_at: row.get("paused_at"),
    }
}
