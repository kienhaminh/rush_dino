//! Explicit activation of the background workers, separate from core readiness.
use std::sync::atomic::Ordering;

use rushdino_common::{AppError, Result};

use crate::AppState;

impl AppState {
    /// Activate the engine background work and the dream scheduler once across all clones of this app.
    /// Core app construction does not call it; the serving entry point does.
    pub async fn start_background_workers(&self) -> Result<()> {
        self.background_workers
            .get_or_try_init(|| async {
                let pool = self.pool();
                rushdino_agent::dreaming::runs::mark_boot(chrono::Utc::now());
                if let Err(error) = rushdino_agent::dreaming::runs::interrupt_stale(&pool).await {
                    tracing::warn!(%error, "interrupted dreams not marked");
                }

                // Serialize activation with provider replacement. There are no suspension
                // points after activation starts, so cancellation cannot half-publish it.
                let _refresh = self.runtime.refresh_lock.lock().await;
                self.runtime
                    .engine_background_enabled
                    .store(true, Ordering::Release);
                if let Some(engine) = self.engine_opt() {
                    engine.start_background_work();
                }
                if let Err(error) = self.telegram.start_all_workers(self).await {
                    tracing::warn!(%error, "failed to start Telegram pollers");
                }
                crate::channels::spawn_outbox_worker(self.clone());
                crate::dream_schedule::spawn_dream_scheduler(self.clone());
                Ok::<(), AppError>(())
            })
            .await?;
        Ok(())
    }
}
