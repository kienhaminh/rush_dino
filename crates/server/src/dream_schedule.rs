//! Starts the dream when it is due (ADR 0035), on one schedule: once a day in the configured
//! overnight window, or at the next idle period after a missed window.
use chrono::{DateTime, Local, Utc};
use tokio::time::Duration;

use rushdino_common::{AppError, Result};
use rushdino_dreaming as dreaming;

use crate::runtime_state::RuntimeState;

pub(crate) const TICK: Duration = Duration::from_secs(60);

pub(crate) async fn run_due_dream_once(runtime: &RuntimeState, booted: DateTime<Utc>) {
    if let Err(error) = run_due_dream(runtime, booted).await {
        tracing::warn!(%error, "scheduled dream did not run");
    }
}

async fn run_due_dream(runtime: &RuntimeState, booted: DateTime<Utc>) -> Result<()> {
    let pool = runtime.pool();
    let settings = runtime.config().dreaming.clone();
    if let Err(error) =
        dreaming::flush_staged_changes(pool.as_ref(), settings.idle_commit_cooldown_minutes).await
    {
        tracing::warn!(%error, "could not flush staged dream changes");
    }
    if settings.scheduled {
        if let Err(error) = dreaming::collect_task_signals(pool.as_ref()).await {
            tracing::warn!(%error, "task diagnostics deferred");
        }
    }
    let Some(engine) = runtime.engine_opt() else {
        return Ok(());
    };
    let last_started = dreaming::runs::last_started(pool.as_ref())
        .await?
        .and_then(|started| DateTime::parse_from_rfc3339(&started).ok())
        .map(|started| started.with_timezone(&Local).naive_local());
    let idle_for = idle_for(pool.as_ref(), booted).await?;
    if !dreaming::schedule::is_due(
        &settings,
        Local::now().naive_local(),
        last_started,
        idle_for,
    ) {
        return Ok(());
    }
    match rushdino_dreaming::Dreamer::from_engine(&engine)
        .run(settings)
        .await
    {
        Ok(_) | Err(AppError::Conflict(_)) => Ok(()),
        Err(error) => Err(error),
    }
}

/// How long no run has been queued or running, counted from the last run's update or from
/// boot; `None` while one is active.
async fn idle_for(
    pool: &sqlx::SqlitePool,
    booted: DateTime<Utc>,
) -> Result<Option<chrono::Duration>> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE state IN ('queued','running'))",
    )
    .fetch_one(pool)
    .await?;
    if active {
        return Ok(None);
    }
    let last: Option<String> = sqlx::query_scalar("SELECT MAX(updated_at) FROM runtime_runs")
        .fetch_one(pool)
        .await?;
    let since = last
        .and_then(|last| DateTime::parse_from_rfc3339(&last).ok())
        .map(|last| last.with_timezone(&Utc))
        .map_or(booted, |last| last.max(booted));
    Ok(Some(Utc::now() - since))
}
