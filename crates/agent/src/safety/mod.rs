//! Update-maintenance admission and auto-pause of failing Agents.
mod auto_pause;
mod maintenance;

pub use auto_pause::{AutoPause, ItemHealth, ItemKind, AUTO_PAUSED_FAILURES};
pub use maintenance::MaintenanceAdmission;

use rushdino_common::{AppError, HaltReason};

pub fn agent_paused(agent: &str) -> AppError {
    AppError::Halted(HaltReason::AgentPaused, format!("agent {agent} is paused"))
}

pub struct Safety {
    pub maintenance: std::sync::Arc<MaintenanceAdmission>,
    pub auto_pause: std::sync::Arc<AutoPause>,
}

impl Safety {
    pub async fn load(
        pool: sqlx::SqlitePool,
        failures_before_pause: u32,
    ) -> rushdino_common::Result<Self> {
        Ok(Self {
            maintenance: std::sync::Arc::new(MaintenanceAdmission::default()),
            auto_pause: std::sync::Arc::new(AutoPause::new(pool, failures_before_pause)),
        })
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
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let threshold =
        rushdino_common::config::LimitsConfig::default().consecutive_failures_before_pause;
    std::sync::Arc::new(Safety::load(pool, threshold).await.unwrap())
}
