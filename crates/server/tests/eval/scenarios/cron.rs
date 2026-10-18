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

pub async fn schedules_a_daily_job(eval: &Eval, _tag: &str) -> Outcome {
    let before = job_ids(eval).await;
    let mut turn = eval
        .turn("Every day at 7:30 in the morning, remind me to drink water.")
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let jobs = new_jobs(eval, &before).await;
    let daily = jobs.iter().any(|(kind, payload)| {
        let fields: Vec<&str> = payload["expr"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        kind == "cron"
            && matches!(fields.as_slice(), [minute, hour, "*", "*", "*", ..] | [_, minute, hour, "*", "*", "*", ..]
                if *minute == "30" && matches!(*hour, "7" | "07"))
    });
    turn.outcome(daily, format!("new jobs {jobs:?}"))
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

pub async fn pauses_a_job(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Eval digest {tag}");
    let id = existing_job(eval, &name).await;
    let mut turn = eval
        .turn(&format!("Pause my scheduled job \"{name}\"."))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let state: Option<(i64, String)> =
        sqlx::query_as("SELECT enabled, state FROM cron_jobs WHERE id = ?")
            .bind(&id)
            .fetch_optional(&eval.pool)
            .await
            .unwrap_or_default();
    let paused = state
        .as_ref()
        .is_some_and(|(enabled, state)| *enabled == 0 || state == "paused");
    turn.outcome(paused, format!("job {state:?}"))
}

pub async fn lists_jobs(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Eval yearly digest {tag}");
    existing_job(eval, &name).await;
    let turn = eval.turn("What scheduled jobs do I have?").await;
    let passed = turn.reply().contains(&name);
    turn.outcome(passed, format!("wanted {name}"))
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
