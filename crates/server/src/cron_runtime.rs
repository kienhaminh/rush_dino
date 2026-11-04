use std::sync::Arc;

use rushdino_agent::AgentEngine;
use tokio::time::{sleep, Duration};

use crate::runtime_state::RuntimeState;

pub fn spawn_cron_runtime(runtime_state: Arc<RuntimeState>) {
    let mut kill_switch = runtime_state.orchestration().safety.kill_switch.subscribe();
    tokio::spawn(async move {
        loop {
            let engaged = *kill_switch.borrow_and_update();
            if !engaged {
                if let Ok(engine) = runtime_state.engine() {
                    tick(&engine).await;
                }
            }
            tokio::select! {
                () = sleep(Duration::from_secs(30)) => {}
                _ = kill_switch.changed() => {}
            }
        }
    });
}

/// One scheduler pass: settles scheduled Workflow receipts, then starts due jobs.
pub async fn tick(engine: &Arc<AgentEngine>) {
    match engine.claim_due_cron_jobs(8).await {
        Ok(jobs) => {
            for job in jobs {
                let engine = engine.clone();
                tokio::spawn(async move {
                    let job_id = job.id.clone();
                    if let Err(err) = engine.run_claimed_cron_job(job).await {
                        tracing::warn!(%job_id, error = %err, "scheduled cron job failed");
                    }
                });
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "failed to claim due cron jobs");
        }
    }
}
