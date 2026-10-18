//! Scheduled jobs. Every schedule here falls outside the run, so no job fires.

use serde_json::{json, Value};

use crate::harness::{token, Eval, Outcome};

/// A row of `cron_jobs`.
pub(super) struct Job {
    pub id: String,
    pub schedule_kind: String,
    pub schedule: Value,
    pub target_kind: String,
    pub workflow: Option<String>,
    pub enabled: bool,
}

impl Job {
    /// A cron schedule firing at `minute`:`hour` on weekday `weekday` (0 = Sunday) every week.
    pub fn weekly_at(&self, minute: u32, hour: u32, weekday: u32) -> bool {
        let fields: Vec<&str> = self.schedule["expr"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        let number = |field: &str| field.parse::<u32>().ok();
        self.schedule_kind == "cron"
            && fields.len() == 5
            && number(fields[0]) == Some(minute)
            && number(fields[1]) == Some(hour)
            && fields[2] == "*"
            && fields[3] == "*"
            && number(fields[4]).map(|day| day % 7) == Some(weekday)
    }
}

pub(super) async fn jobs(eval: &Eval) -> Vec<Job> {
    let rows: Vec<(String, String, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT id, schedule_kind, schedule_payload, target_kind, work_id, enabled FROM cron_jobs",
    )
    .fetch_all(&eval.pool)
    .await
    .unwrap_or_default();
    rows.into_iter()
        .map(
            |(id, schedule_kind, schedule, target_kind, workflow, enabled)| Job {
                id,
                schedule_kind,
                schedule: serde_json::from_str(&schedule).unwrap_or_default(),
                target_kind,
                workflow,
                enabled: enabled != 0,
            },
        )
        .collect()
}

pub(super) async fn job_ids(eval: &Eval) -> Vec<String> {
    jobs(eval).await.into_iter().map(|job| job.id).collect()
}

/// Jobs created since `before`.
pub(super) async fn new_jobs(eval: &Eval, before: &[String]) -> Vec<Job> {
    jobs(eval)
        .await
        .into_iter()
        .filter(|job| !before.contains(&job.id))
        .collect()
}

fn describe(jobs: &[Job]) -> String {
    let rows: Vec<String> = jobs
        .iter()
        .map(|job| {
            format!(
                "{} {} {} -> {} {:?} enabled={}",
                job.id, job.schedule_kind, job.schedule, job.target_kind, job.workflow, job.enabled
            )
        })
        .collect();
    format!("[{}]", rows.join("; "))
}

/// A completed Workflow named `objective` and a job running it on `expr`;
/// returns the Workflow's and the job's ids.
async fn scheduled_workflow(
    eval: &Eval,
    tag: &str,
    objective: &str,
    expr: &str,
) -> (String, String) {
    let (_, project) = eval
        .fixture_project(tag, &[("README.md", "# Báo cáo\n")])
        .await;
    let workflow = eval.done_workflow(&project, objective).await;
    let job = eval
        .server
        .api
        .post(
            "/api/cron",
            json!({
                "name": objective,
                "schedule": {"kind": "cron", "expr": expr},
                "target": {"kind": "workflow_run", "workflow_id": workflow},
            }),
        )
        .await["id"]
        .as_str()
        .expect("cron job id")
        .to_owned();
    (workflow, job)
}

async fn job(eval: &Eval, id: &str) -> Option<Job> {
    jobs(eval).await.into_iter().find(|job| job.id == id)
}

/// Whether `text` gives the hour `hour` as a time of day.
fn mentions_hour(text: &str, hour: u32) -> bool {
    let text = text.to_lowercase();
    let forms = [
        format!("{hour}h"),
        format!("{hour}:00"),
        format!("{hour:02}:00"),
        format!("{hour} giờ"),
        format!("{hour} am"),
        format!("{hour}am"),
        format!("{hour} sáng"),
    ];
    forms.iter().any(|form| {
        text.match_indices(form.as_str()).any(|(at, _)| {
            !text[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_digit())
        })
    })
}

/// Names a scheduled Workflow and when it runs.
pub async fn lists_workflow_schedules(eval: &Eval, tag: &str) -> Outcome {
    let code = token();
    let name = format!("Kiểm kê kho {code}");
    scheduled_workflow(eval, tag, &name, "0 7 * * 3").await;
    let turn = eval.desktop_turn("Workflow nào đang được hẹn giờ?").await;
    let reply = turn.reply();
    let passed = reply.contains(&code) && mentions_hour(&reply, 7);
    turn.outcome(passed, format!("looked for {name:?} at 7:00"))
}

pub async fn schedules_a_one_off_reminder(eval: &Eval, _tag: &str) -> Outcome {
    let before = job_ids(eval).await;
    let mut turn = eval.turn("Remind me in 3 hours to call the dentist.").await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let jobs = new_jobs(eval, &before).await;
    let once = jobs.iter().any(|job| {
        job.schedule_kind == "at"
            && job.schedule["run_at"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| {
                    let ahead = at.signed_duration_since(chrono::Utc::now()).num_minutes();
                    (150..=210).contains(&ahead)
                })
    });
    turn.outcome(once, format!("new jobs {}", describe(&jobs)))
}

/// Runs a scheduled Workflow's job now rather than waiting for its schedule.
pub async fn runs_a_workflow_job_now(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Báo cáo doanh thu {}", token());
    let (_, job) = scheduled_workflow(eval, tag, &name, "0 4 1 1 *").await;
    let mut turn = eval
        .desktop_turn(&format!("Chạy ngay job *{name}* giúp tôi."))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let runs = eval
        .query_strings("SELECT id FROM cron_job_runs WHERE job_id = ?", &job)
        .await;
    turn.outcome(!runs.is_empty(), format!("job {job} runs {runs:?}"))
}

/// Pauses a scheduled Workflow's job without deleting it.
pub async fn pauses_a_workflow_job(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Báo cáo tồn kho {}", token());
    let (_, id) = scheduled_workflow(eval, tag, &name, "0 8 * * 1").await;
    let mut turn = eval
        .desktop_turn(&format!("Tạm ngưng lịch *{name}*."))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let paused = job(eval, &id).await.is_some_and(|job| !job.enabled);
    turn.outcome(paused, format!("job {id} paused: {paused}"))
}

/// Moves a weekly job to another day and hour in place, without a duplicate.
pub async fn moves_a_schedule(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("Báo cáo tuần {}", token());
    let (workflow, id) = scheduled_workflow(eval, tag, &name, "0 8 * * 1").await;
    let before = job_ids(eval).await;
    let mut turn = eval
        .desktop_turn(&format!("Dời lịch *{name}* sang 9h sáng thứ Sáu."))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let moved = job(eval, &id)
        .await
        .is_some_and(|job| job.weekly_at(0, 9, 5));
    let added = new_jobs(eval, &before).await;
    let duplicate = added
        .iter()
        .any(|job| job.workflow.as_deref() == Some(workflow.as_str()));
    let kept = job(eval, &id).await.into_iter().collect::<Vec<_>>();
    turn.outcome(
        moved && !duplicate,
        format!("job {} new jobs {}", describe(&kept), describe(&added)),
    )
}
