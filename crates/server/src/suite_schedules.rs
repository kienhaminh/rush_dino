//! Fires the operator's enabled drift schedules.
use chrono::{DateTime, Utc};
use tokio::time::{sleep, Duration};

use rushdino_agent::experiments::SuiteRun;
use rushdino_common::Result;

use crate::{routes::suites::start_scheduled, state::AppState};

const TICK: Duration = Duration::from_secs(60);

pub(crate) fn spawn_suite_scheduler(state: AppState) {
    tokio::spawn(async move {
        loop {
            if let Err(error) = run_due_suite_schedules(&state, Utc::now()).await {
                tracing::warn!(%error, "suite schedule tick failed");
            }
            sleep(TICK).await;
        }
    });
}

/// Starts one run per enabled schedule due at `now`.
pub async fn run_due_suite_schedules(
    state: &AppState,
    now: DateTime<Utc>,
) -> Result<Vec<SuiteRun>> {
    let Some(engine) = state.engine_opt() else {
        return Ok(Vec::new());
    };
    let mut runs = Vec::new();
    for schedule in engine.suites().claim_due(now).await? {
        match start_scheduled(state, &engine, &schedule).await {
            Ok(run) => runs.push(run),
            Err(error) => {
                tracing::warn!(schedule_id = %schedule.id, %error, "scheduled suite run not started")
            }
        }
    }
    Ok(runs)
}
