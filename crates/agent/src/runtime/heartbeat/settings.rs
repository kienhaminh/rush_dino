//! Persistent operator settings for the global Heartbeat cycle and crash watchdog.

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

pub const MIN_RECONCILE_INTERVAL_SECS: i64 = 60;
pub const MAX_RECONCILE_INTERVAL_SECS: i64 = 86_400;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct HeartbeatSettings {
    pub enabled: bool,
    pub self_heal_enabled: bool,
    pub reconcile_interval_secs: i64,
}

#[derive(Clone)]
pub struct HeartbeatSettingsStore {
    pool: SqlitePool,
}

impl HeartbeatSettingsStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn enabled(&self) -> Result<bool> {
        Ok(
            sqlx::query_scalar("SELECT enabled FROM heartbeat_settings WHERE id = 1")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    pub async fn get(&self) -> Result<HeartbeatSettings> {
        Ok(sqlx::query_as(
            "SELECT enabled, self_heal_enabled, reconcile_interval_secs \
             FROM heartbeat_settings WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn update(
        &self,
        enabled: Option<bool>,
        self_heal_enabled: Option<bool>,
        reconcile_interval_secs: Option<i64>,
    ) -> Result<HeartbeatSettings> {
        let current = self.get().await?;
        let interval = reconcile_interval_secs.unwrap_or(current.reconcile_interval_secs);
        if !(MIN_RECONCILE_INTERVAL_SECS..=MAX_RECONCILE_INTERVAL_SECS).contains(&interval) {
            return Err(AppError::Validation(format!(
                "reconcile_interval_secs must be between {MIN_RECONCILE_INTERVAL_SECS} and {MAX_RECONCILE_INTERVAL_SECS}"
            )));
        }
        let next = HeartbeatSettings {
            enabled: enabled.unwrap_or(current.enabled),
            self_heal_enabled: self_heal_enabled.unwrap_or(current.self_heal_enabled),
            reconcile_interval_secs: interval,
        };
        sqlx::query(
            "UPDATE heartbeat_settings SET enabled = ?, self_heal_enabled = ?, reconcile_interval_secs = ? WHERE id = 1",
        )
        .bind(next.enabled)
        .bind(next.self_heal_enabled)
        .bind(next.reconcile_interval_secs)
        .execute(&self.pool)
        .await?;
        Ok(next)
    }
}
