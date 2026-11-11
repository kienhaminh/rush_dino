//! Starts the global dream and one dream per Project when they are due (ADR 0035), on one
//! schedule: once a day in the configured overnight window, or at the next idle period after a
//! missed window. Due dreams run one at a time: every Project's in Project order, then the
//! global dream, each to its end. A Project with nothing new since its checkpoint ends its
//! dream as skipped.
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

async fn run_due_dreams(state: &AppState, booted: DateTime<Utc>) -> Result<()> {
    let projects: Vec<String> =
        sqlx::query_scalar("SELECT id FROM projects ORDER BY created_at, id")
            .fetch_all(state.pool().as_ref())
            .await?;
    // Project dreams finish first, so the global dream reads what they raised tonight.
    let scopes = projects
        .into_iter()
        .map(DreamScope::Project)
        .chain([DreamScope::Global]);
    for scope in scopes {
        if let Err(error) = run_due_dream(state, booted, scope.clone()).await {
            tracing::warn!(scope = scope.as_str(), %error, "scheduled dream did not run");
        }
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
    let idle_for = crate::idle_activity::runtime_idle_for(pool.as_ref(), booted).await?;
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
        .dreamer(&scope)
        .await
        .run(scope, DreamTrigger::Schedule, settings)
        .await
    {
        Ok(_) | Err(AppError::Conflict(_)) => Ok(()),
        Err(error) => Err(error),
    }
}
