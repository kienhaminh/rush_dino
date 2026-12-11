//! Where bots' commands connect: one `egress_hosts` row per bot and host, and a security log
//! event the first time a bot reaches a host that is not on the known list.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use rushdino_common::{
    security_log::{self, ActorKind, NewEvent},
    Result,
};
use sqlx::SqlitePool;

use super::verdict::Verdict;

type Key = (String, String, u16);

pub(crate) struct Recorder {
    pool: Arc<SqlitePool>,
    /// Hosts this process already wrote a row for; later connections are only counted.
    seen: Mutex<HashSet<Key>>,
    /// Connections counted since the last flush.
    pending: Mutex<HashMap<Key, i64>>,
}

impl Recorder {
    pub(crate) fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            seen: Mutex::default(),
            pending: Mutex::default(),
        }
    }

    /// Records one connection of `bot` to `host:port`.
    pub(crate) async fn connected(&self, bot: &str, host: &str, port: u16, verdict: Verdict) {
        let key = (bot.to_owned(), host.to_owned(), port);
        let first = self
            .seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.clone());
        if !first {
            *self
                .pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry(key)
                .or_default() += 1;
            return;
        }
        if let Err(error) = self.first_sighting(bot, host, port, verdict).await {
            tracing::warn!(%error, bot, host, port, "egress host not recorded");
        }
    }

    async fn first_sighting(
        &self,
        bot: &str,
        host: &str,
        port: u16,
        verdict: Verdict,
    ) -> Result<()> {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        // `connections` is 1 only on the row this statement created.
        let connections: i64 = sqlx::query_scalar(
            "INSERT INTO egress_hosts (bot_id, host, port, verdict, connections, first_at, last_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5)
             ON CONFLICT (bot_id, host, port) DO UPDATE SET
                 connections = connections + 1, verdict = excluded.verdict,
                 last_at = excluded.last_at
             RETURNING connections",
        )
        .bind(bot)
        .bind(host)
        .bind(i64::from(port))
        .bind(verdict.as_str())
        .bind(&now)
        .fetch_one(self.pool.as_ref())
        .await?;
        if connections == 1 && verdict != Verdict::Known {
            security_log::record(
                self.pool.as_ref(),
                NewEvent {
                    actor_kind: ActorKind::Bot,
                    actor_id: bot.to_owned(),
                    kind: "egress_new_host".to_owned(),
                    subject: format!("{host}:{port}"),
                    detail: serde_json::json!({ "verdict": verdict.as_str() }),
                },
            )
            .await?;
        }
        Ok(())
    }

    /// Writes the connections counted since the last flush.
    pub(crate) async fn flush(&self) {
        let pending = std::mem::take(
            &mut *self
                .pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        if pending.is_empty() {
            return;
        }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        for ((bot, host, port), count) in pending {
            let written = sqlx::query(
                "UPDATE egress_hosts SET connections = connections + ?1, last_at = ?2
                 WHERE bot_id = ?3 AND host = ?4 AND port = ?5",
            )
            .bind(count)
            .bind(&now)
            .bind(&bot)
            .bind(&host)
            .bind(i64::from(port))
            .execute(self.pool.as_ref())
            .await;
            if let Err(error) = written {
                tracing::warn!(%error, bot, host, port, "egress count not written");
            }
        }
    }
}

/// One row of `egress_hosts`.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EgressHost {
    pub bot_id: String,
    pub host: String,
    pub port: i64,
    pub verdict: String,
    pub connections: i64,
    pub first_at: String,
    pub last_at: String,
}

/// The hosts bots reached, most recent first; `verdict` narrows them to one label.
pub async fn list(
    pool: &SqlitePool,
    bot: Option<&str>,
    verdict: Option<&str>,
    limit: u32,
) -> Result<Vec<EgressHost>> {
    let rows = sqlx::query_as(
        "SELECT bot_id, host, port, verdict, connections, first_at, last_at FROM egress_hosts
         WHERE (?1 IS NULL OR bot_id = ?1) AND (?2 IS NULL OR verdict = ?2)
         ORDER BY last_at DESC, bot_id, host, port LIMIT ?3",
    )
    .bind(bot)
    .bind(verdict)
    .bind(i64::from(limit.clamp(1, 1000)))
    .fetch_all(pool)
    .await?;
    Ok(rows)
}
