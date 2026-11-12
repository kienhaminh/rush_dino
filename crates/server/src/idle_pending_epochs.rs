//! Applies pending prompt Epochs at an operator-idle boundary.
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rushdino_common::{AppConfig, Result};

use crate::{idle_activity, runtime_state::RuntimeState};

/// The server cancels this worker before shutting down the runtime.
pub(crate) async fn run(runtime: Arc<RuntimeState>) {
    let booted = Utc::now();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        if let Err(error) = run_once(&runtime, booted).await {
            tracing::warn!(%error, "idle pending epoch scan failed");
        }
    }
}

pub(crate) async fn run_once(runtime: &RuntimeState, booted: DateTime<Utc>) -> Result<()> {
    let _refresh = runtime.refresh_lock.lock().await;
    let config = AppConfig::load_from_path(runtime.config_path())?;
    if !idle_activity::operator_idle_for(
        runtime.pool().as_ref(),
        booted,
        config.prompt.pending_epoch_idle_minutes,
    )
    .await?
    {
        return Ok(());
    }
    let Some(engine) = runtime.engine_opt() else {
        return Ok(());
    };
    let refreshed = engine
        .apply_pending_conversation_epochs(Some(
            Utc::now()
                - chrono::Duration::minutes(i64::from(config.prompt.pending_epoch_idle_minutes)),
        ))
        .await?;
    if !refreshed.is_empty() {
        tracing::info!(
            count = refreshed.len(),
            "pending prompt epochs applied during operator idle"
        );
    }
    Ok(())
}

/// Resolve the current engine at completion, not the engine that began the dream.
pub(crate) async fn after_dream(runtime: Arc<RuntimeState>) -> Result<()> {
    let _refresh = runtime.refresh_lock.lock().await;
    if let Some(engine) = runtime.engine_opt() {
        let refreshed = engine.apply_pending_conversation_epochs(None).await?;
        if !refreshed.is_empty() {
            tracing::info!(
                count = refreshed.len(),
                "pending prompt epochs applied after dream"
            );
        }
    }
    Ok(())
}
