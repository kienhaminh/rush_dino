//! Starts the dream when it is due (ADR 0035), on one schedule: once a day in the configured
//! overnight window, or at the next idle period after a missed window.
use chrono::{DateTime, Local, Utc};
use tokio::time::{sleep, Duration};

use rushdino_agent::dreaming::{self, DreamScope, DreamTrigger};
use rushdino_common::{AppError, Result};

use crate::state::AppState;

const TICK: Duration = Duration::from_secs(60);

pub(crate) fn spawn_dream_scheduler(state: AppState) {
    let booted = Utc::now();
    tokio::spawn(async move {
        loop {
            sleep(TICK).await;
            if let Err(error) = run_due_dreams(&state, booted).await {
                tracing::warn!(%error, "dream schedule tick failed");
            }
        }
    });
}

/// One scheduler pass of the overnight loop.
async fn run_due_dreams(state: &AppState, booted: DateTime<Utc>) -> Result<()> {
    if let Err(error) = run_due_dream(state, booted, DreamScope::Global).await {
        tracing::warn!(%error, "scheduled dream did not run");
    }
    Ok(())
}

async fn run_due_dream(state: &AppState, booted: DateTime<Utc>, scope: DreamScope) -> Result<()> {
    let Some(engine) = state.engine_opt() else {
        return Ok(());
    };
    let pool = state.pool();
    let last_started = dreaming::runs::last_started(pool.as_ref(), &scope)
        .await?
        .and_then(|started| DateTime::parse_from_rfc3339(&started).ok())
        .map(|started| started.with_timezone(&Local).naive_local());
    let idle_for = idle_for(pool.as_ref(), booted).await?;
    let settings = state.config().dreaming.clone();
    if !dreaming::schedule::is_due(
        &settings,
        Local::now().naive_local(),
        last_started,
        idle_for,
    ) {
        return Ok(());
    }
    match engine
        .dreamer()
        .await?
        .run(
            scope,
            DreamTrigger::Schedule,
            settings,
            crate::idle_pending_epochs::after_dream(state.runtime.clone()),
        )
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
