//! Applies pending prompt Epochs when the operator has been idle long enough.
use std::sync::Arc;

use chrono::Utc;

use crate::idle_activity;
use crate::runtime_state::RuntimeState;

fn tick() -> std::time::Duration {
    std::env::var("RUSHDINO_IDLE_EPOCH_TICK_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(std::time::Duration::from_secs)
        .filter(|duration| !duration.is_zero())
        .unwrap_or_else(|| std::time::Duration::from_secs(60))
}

/// Starts the idle pending-Epoch worker (tests and production `run()`).
pub fn spawn(runtime: Arc<RuntimeState>) {
    let booted = Utc::now();
    tokio::spawn(async move {
        if let Err(error) = run_loop(runtime, booted).await {
            tracing::warn!(%error, "idle pending epoch worker exited");
        }
    });
}

async fn run_loop(runtime: Arc<RuntimeState>, booted: chrono::DateTime<Utc>) -> rushdino_common::Result<()> {
    loop {
        tokio::time::sleep(tick()).await;
        let config =
            rushdino_common::AppConfig::load_from_path(runtime.config_path())?;
        let minutes = config.prompt.pending_epoch_idle_minutes;
        if !idle_activity::operator_idle_for(runtime.pool().as_ref(), booted, minutes).await? {
            continue;
        }
        let Some(engine) = runtime.engine_opt() else {
            continue;
        };
        match engine.apply_pending_conversation_epochs().await {
            Ok(refreshed) if !refreshed.is_empty() => {
                tracing::info!(
                    count = refreshed.len(),
                    "pending prompt epochs applied during operator idle"
                );
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "idle pending epoch apply failed"),
        }
    }
}
