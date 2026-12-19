//! Update-maintenance admission, auto-pause of failing Agents, and spend budgets.
pub mod action_origin;
pub(crate) mod action_review;
mod auto_pause;
pub mod boundary_review;
mod budget;
pub mod caller;
pub mod grounding;
pub mod input_validation;
mod maintenance;

pub use auto_pause::{AutoPause, ItemHealth, ItemKind, AUTO_PAUSED_BOUNDARY, AUTO_PAUSED_FAILURES};
pub use budget::SpendBudgetStatus;
pub use maintenance::MaintenanceAdmission;

use std::sync::{Arc, RwLock};

use rushdino_common::{config::LimitsConfig, AppError, HaltReason};
use sqlx::SqlitePool;

pub fn agent_paused(agent: &str) -> AppError {
    AppError::Halted(HaltReason::AgentPaused, format!("agent {agent} is paused"))
}

pub struct Safety {
    pool: SqlitePool,
    limits: RwLock<LimitsConfig>,
    budget_cache: tokio::sync::Mutex<Option<(std::time::Instant, SpendBudgetStatus)>>,
    pub maintenance: Arc<MaintenanceAdmission>,
    pub auto_pause: Arc<AutoPause>,
}

impl Safety {
    pub async fn load(
        pool: SqlitePool,
        failures_before_pause: u32,
    ) -> rushdino_common::Result<Self> {
        let limits = LimitsConfig {
            consecutive_failures_before_pause: failures_before_pause,
            ..Default::default()
        };
        Ok(Self {
            auto_pause: Arc::new(AutoPause::new(pool.clone(), failures_before_pause)),
            maintenance: Arc::new(MaintenanceAdmission::default()),
            limits: RwLock::new(limits),
            budget_cache: tokio::sync::Mutex::new(None),
            pool,
        })
    }

    pub fn with_limits(self, limits: LimitsConfig) -> Self {
        self.set_limits(limits);
        self
    }

    pub fn set_limits(&self, limits: LimitsConfig) {
        self.auto_pause
            .set_threshold(limits.consecutive_failures_before_pause);
        *self.limits.write().expect("safety limits lock poisoned") = limits;
        if let Ok(mut guard) = self.budget_cache.try_lock() {
            *guard = None;
        }
    }

    pub fn limits(&self) -> LimitsConfig {
        self.limits
            .read()
            .expect("safety limits lock poisoned")
            .clone()
    }

    /// Counts one Agent run toward its auto-pause; logs instead of failing the caller.
    pub async fn record_agent(&self, agent: &str, run_id: &str, failed: bool) {
        let recorded = if failed {
            self.auto_pause
                .record_failure(ItemKind::Agent, agent, run_id)
                .await
                .map(|_| ())
        } else {
            self.auto_pause.record_success(ItemKind::Agent, agent).await
        };
        if let Err(error) = recorded {
            tracing::warn!(agent, %error, "agent failure count update failed");
        }
    }

    /// Records a run's outcome.
    pub async fn record_agent_outcome<T>(
        &self,
        agent: &str,
        run_id: &str,
        outcome: &rushdino_common::Result<T>,
    ) {
        self.record_agent(agent, run_id, outcome.is_err()).await;
    }
}

#[cfg(test)]
pub(crate) async fn test_safety() -> std::sync::Arc<Safety> {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let threshold =
        rushdino_common::config::LimitsConfig::default().consecutive_failures_before_pause;
    std::sync::Arc::new(Safety::load(pool, threshold).await.unwrap())
}
