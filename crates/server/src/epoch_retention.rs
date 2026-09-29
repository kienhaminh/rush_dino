use std::sync::Arc;

use rushdino_common::AppConfig;
use tokio::time::{sleep, Duration};

use crate::runtime_state::RuntimeState;

pub fn spawn_epoch_retention(runtime: Arc<RuntimeState>) {
    tokio::spawn(async move {
        loop {
            let result = async {
                let config = AppConfig::load_from_path(runtime.config_path())?;
                if config.prompt.epoch_retention_days == 0 {
                    return Ok(None);
                }
                rushdino_agent::epoch::retention::run(
                    runtime.pool().as_ref(),
                    config.prompt.epoch_retention_days,
                    chrono::Utc::now(),
                    false,
                )
                .await
                .map(Some)
            }
            .await;
            match result {
                Ok(Some(report))
                    if report.epochs_deleted > 0 || report.history_entries_deleted > 0 =>
                {
                    tracing::info!(
                        epochs_deleted = report.epochs_deleted,
                        history_entries_deleted = report.history_entries_deleted,
                        "epoch retention finished"
                    );
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "epoch retention failed"),
            }
            sleep(Duration::from_secs(24 * 60 * 60)).await;
        }
    });
}
