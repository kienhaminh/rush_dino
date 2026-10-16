//! Kill switch and auto-pause of failing cron jobs and Agents.
mod auto_pause;
pub mod guarded;
mod kill_switch;

pub(crate) use auto_pause::health_of;
pub use auto_pause::{AutoPause, ItemHealth, ItemKind, AUTO_PAUSED_FAILURES};
pub use kill_switch::{KillSwitch, KillSwitchState};

use rushdino_common::{AppError, HaltReason};

pub const KILL_SWITCH: &str = HaltReason::KillSwitch.as_str();
pub const AGENT_PAUSED: &str = HaltReason::AgentPaused.as_str();

pub fn halted() -> AppError {
    AppError::Halted(
        HaltReason::KillSwitch,
        "autonomous work is halted".to_owned(),
    )
}

pub fn agent_paused(agent: &str) -> AppError {
    AppError::Halted(HaltReason::AgentPaused, format!("agent {agent} is paused"))
}

pub fn is_halted(error: &AppError) -> bool {
    matches!(error, AppError::Halted(HaltReason::KillSwitch, _))
}

pub struct Safety {
    pub kill_switch: std::sync::Arc<KillSwitch>,
    pub auto_pause: std::sync::Arc<AutoPause>,
}

impl Safety {
    pub async fn load(
        pool: sqlx::SqlitePool,
        failures_before_pause: u32,
    ) -> rushdino_common::Result<Self> {
        Ok(Self {
            kill_switch: std::sync::Arc::new(KillSwitch::load(pool.clone()).await?),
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

    /// Records a run's outcome; kill-switch aborts are not counted.
    pub async fn record_agent_outcome<T>(
        &self,
        agent: &str,
        run_id: &str,
        outcome: &rushdino_common::Result<T>,
    ) {
        match outcome {
            Err(error) if is_halted(error) => {}
            outcome => self.record_agent(agent, run_id, outcome.is_err()).await,
        }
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
