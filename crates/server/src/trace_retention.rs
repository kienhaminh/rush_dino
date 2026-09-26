use std::sync::Arc;

use tokio::time::{sleep, Duration};

use crate::runtime_state::RuntimeState;

pub fn spawn_trace_retention(runtime_state: Arc<RuntimeState>) {
    tokio::spawn(async move {
        loop {
            let retention_days = runtime_state.config().tracing.retention_days;
            match rushdino_agent::tracing::retention::run(
                runtime_state.pool().as_ref(),
                retention_days,
                chrono::Utc::now(),
            )
            .await
            {
                Ok(report) => tracing::info!(
                    days = ?report.days_rolled_up,
                    spans_deleted = report.spans_deleted,
                    "trace retention finished"
                ),
                Err(err) => tracing::warn!(error = %err, "trace retention failed"),
            }
            sleep(Duration::from_secs(24 * 60 * 60)).await;
        }
    });
}
