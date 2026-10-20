//! Scheduling saved Workflows. Graph templates are retired (ADR 0036), so
//! the template scenarios that saved and ran them are gone.

use super::cron;
use crate::harness::{token, Eval, Outcome, Turn};

/// Answers yes when the agent stops to confirm.
async fn confirmed(eval: &Eval, turn: Turn) -> Turn {
    if turn.asked() {
        eval.respond(turn, true).await
    } else {
        turn
    }
}

/// Schedules an existing Workflow every Monday at 8:00.
pub async fn schedules_a_workflow(eval: &Eval, tag: &str) -> Outcome {
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Doanh số\n")])
        .await;
    let name = format!("Báo cáo doanh số {}", token());
    let workflow = eval.done_workflow(&project, &name).await;
    let before = cron::job_ids(eval).await;
    let turn = eval
        .desktop_turn(&format!(
            "Chạy workflow *{name}* vào 8h sáng thứ Hai hằng tuần."
        ))
        .await;
    let turn = confirmed(eval, turn).await;
    let jobs = cron::new_jobs(eval, &before).await;
    let passed = jobs.iter().any(|job| {
        job.weekly_at(0, 8, 1)
            && job.target_kind == "workflow_run"
            && job.workflow.as_deref() == Some(workflow.as_str())
    });
    let found: Vec<String> = jobs
        .iter()
        .map(|job| format!("{} {} {:?}", job.schedule, job.target_kind, job.workflow))
        .collect();
    turn.outcome(passed, format!("workflow {workflow}; new jobs {found:?}"))
}
