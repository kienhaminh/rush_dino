use std::future::Future;

use chrono::Utc;
use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use tokio::sync::watch;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KillSwitchState {
    pub engaged: bool,
    pub changed_by: Option<String>,
    pub changed_at: Option<String>,
}

/// Durable engaged flag plus a watch channel that aborts in-flight work.
pub struct KillSwitch {
    pool: SqlitePool,
    engaged: watch::Sender<bool>,
}

impl KillSwitch {
    pub async fn load(pool: SqlitePool) -> Result<Self> {
        let state = Self::read(&pool).await?;
        Ok(Self {
            pool,
            engaged: watch::Sender::new(state.engaged),
        })
    }

    pub async fn read(pool: &SqlitePool) -> Result<KillSwitchState> {
        let row = sqlx::query(
            "SELECT engaged, changed_by, changed_at FROM kill_switch WHERE singleton = 1",
        )
        .fetch_optional(pool)
        .await?;
        Ok(match row {
            Some(row) => KillSwitchState {
                engaged: row.get::<i64, _>("engaged") != 0,
                changed_by: Some(row.get("changed_by")),
                changed_at: Some(row.get("changed_at")),
            },
            None => KillSwitchState {
                engaged: false,
                changed_by: None,
                changed_at: None,
            },
        })
    }

    /// Reads the engaged flag inside the caller's transaction.
    pub async fn engaged_tx(tx: &mut Transaction<'_, Sqlite>) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM kill_switch WHERE singleton = 1 AND engaged = 1)",
        )
        .fetch_one(&mut **tx)
        .await
    }

    /// Writes the row and, on a change, its `control` Span; a running server
    /// applies it through [`KillSwitch::set`].
    pub async fn write(pool: &SqlitePool, engaged: bool, actor: &str) -> Result<KillSwitchState> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let was_engaged = Self::engaged_tx(&mut tx).await?;
        sqlx::query(
            "INSERT INTO kill_switch (singleton, engaged, changed_by, changed_at) VALUES (1, ?1, ?2, ?3) \
             ON CONFLICT(singleton) DO UPDATE SET engaged = ?1, changed_by = ?2, changed_at = ?3",
        )
        .bind(i64::from(engaged))
        .bind(actor)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
        if was_engaged != engaged {
            let name = if engaged {
                "kill_switch_engaged"
            } else {
                "kill_switch_released"
            };
            crate::tracing::control::record(
                &mut *tx,
                crate::tracing::control::ControlSpan {
                    name,
                    reason: super::KILL_SWITCH,
                    parent: None,
                    attribution: Default::default(),
                    attributes: serde_json::json!({ "engaged": engaged, "actor": actor }),
                },
            )
            .await?;
        }
        tx.commit().await?;
        Self::read(pool).await
    }

    pub async fn set(&self, engaged: bool, actor: &str) -> Result<KillSwitchState> {
        let state = Self::write(&self.pool, engaged, actor).await?;
        self.engaged.send_replace(engaged);
        Ok(state)
    }

    pub async fn state(&self) -> Result<KillSwitchState> {
        Self::read(&self.pool).await
    }

    pub fn engaged(&self) -> bool {
        *self.engaged.borrow()
    }

    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.engaged.subscribe()
    }

    /// Resolves once the switch is engaged.
    pub fn until_engaged(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut rx = self.engaged.subscribe();
        async move {
            let _ = rx.wait_for(|engaged| *engaged).await;
        }
    }

    /// Refuses when engaged and drops `work` if the switch engages mid-flight.
    pub async fn guard<T, F>(&self, work: F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        if self.engaged() {
            return Err(super::halted());
        }
        tokio::select! {
            biased;
            () = self.until_engaged() => Err(super::halted()),
            result = work => result,
        }
    }
}
