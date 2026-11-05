use std::{
    future::Future,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Instant,
};

use chrono::Utc;
use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use tokio::sync::{watch, Mutex};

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
    engagements: watch::Sender<Option<Instant>>,
    admission: Mutex<()>,
    maintenance: AtomicBool,
    maintenance_generation: AtomicU64,
}

impl KillSwitch {
    pub async fn load(pool: SqlitePool) -> Result<Self> {
        let state = Self::read(&pool).await?;
        Ok(Self {
            pool,
            engaged: watch::Sender::new(state.engaged),
            engagements: watch::Sender::new(state.engaged.then(Instant::now)),
            admission: Mutex::new(()),
            maintenance: AtomicBool::new(false),
            maintenance_generation: AtomicU64::new(0),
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
            "INSERT INTO kill_switch (singleton, engaged, changed_by, changed_at, generation) VALUES (1, ?1, ?2, ?3, ?1) \
             ON CONFLICT(singleton) DO UPDATE SET generation=kill_switch.generation + CASE WHEN ?1=1 AND kill_switch.engaged=0 THEN 1 ELSE 0 END, engaged = ?1, changed_by = ?2, changed_at = ?3",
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
        let _admission = self.admission.lock().await;
        let state = Self::write(&self.pool, engaged, actor).await?;
        self.engaged.send_replace(engaged);
        if engaged {
            self.engagements.send_replace(Some(Instant::now()));
        }
        Ok(state)
    }

    /// Serializes an irreversible start with changes to the switch.
    pub async fn admit<T>(&self, start: impl FnOnce() -> Result<T>) -> Result<T> {
        let _admission = self.admission.lock().await;
        if self.engaged() {
            return Err(super::halted());
        }
        if self.maintenance() {
            return Err(rushdino_common::AppError::Conflict(
                "server is preparing for an update".to_owned(),
            ));
        }
        start()
    }

    /// Orders an operator start with switch changes without restricting the operator.
    pub async fn serialize_start<T>(&self, start: impl FnOnce() -> Result<T>) -> Result<T> {
        let _admission = self.admission.lock().await;
        if self.maintenance() {
            return Err(rushdino_common::AppError::Conflict(
                "server is preparing for an update".to_owned(),
            ));
        }
        start()
    }

    /// Closes admission without signaling cancellation to work already running.
    pub async fn set_maintenance(&self, maintenance: bool) {
        let _admission = self.admission.lock().await;
        self.maintenance_generation.fetch_add(1, Ordering::AcqRel);
        self.maintenance.store(maintenance, Ordering::Release);
    }

    /// Starts a maintenance lease and returns its generation for conditional release.
    pub async fn begin_maintenance(&self) -> u64 {
        let _admission = self.admission.lock().await;
        let generation = self.maintenance_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.maintenance.store(true, Ordering::Release);
        generation
    }

    /// Releases a lease only if no newer maintenance request has replaced it.
    pub async fn release_maintenance(&self, generation: u64) -> bool {
        let _admission = self.admission.lock().await;
        if self.maintenance_generation.load(Ordering::Acquire) != generation {
            return false;
        }
        self.maintenance_generation.fetch_add(1, Ordering::AcqRel);
        self.maintenance.store(false, Ordering::Release);
        true
    }

    pub fn maintenance(&self) -> bool {
        self.maintenance.load(Ordering::Acquire)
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

    /// A monotonic signal that retains an engagement even after a rapid release.
    pub fn subscribe_engagements(&self) -> watch::Receiver<Option<Instant>> {
        self.engagements.subscribe()
    }

    /// Resolves once the switch is engaged.
    pub fn until_engaged(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut events = self.engagements.subscribe();
        let already_engaged = self.engaged();
        async move {
            if !already_engaged {
                let _ = events.changed().await;
            }
        }
    }

    /// Refuses when engaged and drops `work` if the switch engages mid-flight.
    pub async fn guard<T, F>(&self, work: F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        let until_engaged = self.until_engaged();
        if self.engaged() {
            return Err(super::halted());
        }
        tokio::select! {
            biased;
            () = until_engaged => Err(super::halted()),
            result = work => result,
        }
    }
}

#[cfg(test)]
#[path = "kill_switch_tests.rs"]
mod tests;
