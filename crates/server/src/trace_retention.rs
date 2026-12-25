use crate::runtime_state::RuntimeState;

pub(crate) async fn run_once(runtime_state: &RuntimeState) {
    let retention_days = runtime_state.config().tracing.retention_days;
    let now = chrono::Utc::now();
    match rushdino_agent::tracing::retention::run(
        runtime_state.pool().as_ref(),
        retention_days,
        now,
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
    let map_days = i64::from(retention_days).max(14);
    match rushdino_context::prune_map_history(runtime_state.pool().as_ref(), map_days, now).await {
        Ok((snapshots, telemetry)) if snapshots > 0 || telemetry > 0 => tracing::info!(
            snapshots_deleted = snapshots,
            telemetry_deleted = telemetry,
            "context map history pruned"
        ),
        Ok(_) => {}
        Err(err) => tracing::warn!(error = %err, "context map retention failed"),
    }
}
