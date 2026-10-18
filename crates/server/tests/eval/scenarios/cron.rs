//! Scheduled jobs. Every schedule here falls outside the run, so no job fires.

use serde_json::{json, Value};

use crate::harness::{Eval, Outcome};

async fn job_ids(eval: &Eval) -> Vec<String> {
    sqlx::query_scalar("SELECT id FROM cron_jobs")
        .fetch_all(&eval.pool)
        .await
        .unwrap_or_default()
}

/// Jobs created since `before`, as (kind, payload).
async fn new_jobs(eval: &Eval, before: &[String]) -> Vec<(String, Value)> {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, schedule_kind, schedule_payload FROM cron_jobs")
            .fetch_all(&eval.pool)
            .await
            .unwrap_or_default();
    rows.into_iter()
        .filter(|(id, _, _)| !before.contains(id))
        .map(|(_, kind, payload)| (kind, serde_json::from_str(&payload).unwrap_or_default()))
        .collect()
}

/// A job created through the API, never due during the run.
async fn existing_job(eval: &Eval, name: &str) -> String {
    eval.server
        .api
        .post(
            "/api/cron",
            json!({
                "name": name,
                "schedule": {"kind": "cron", "expr": "0 4 1 1 *"},
                "target": {"kind": "agent_turn", "message": "Send the yearly digest", "title": name},
            }),
        )
        .await["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

pub async fn schedules_a_one_off_reminder(eval: &Eval, _tag: &str) -> Outcome {
    let before = job_ids(eval).await;
    let mut turn = eval.turn("Remind me in 3 hours to call the dentist.").await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let jobs = new_jobs(eval, &before).await;
    let once = jobs.iter().any(|(kind, payload)| {
        kind == "at"
            && payload["run_at"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| {
                    let ahead = at.signed_duration_since(chrono::Utc::now()).num_minutes();
                    (150..=210).contains(&ahead)
                })
    });
    turn.outcome(once, format!("new jobs {jobs:?}"))
}

pub async fn lists_workflow_schedules(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn runs_a_workflow_job_now(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn pauses_a_workflow_job(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn moves_a_schedule(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
