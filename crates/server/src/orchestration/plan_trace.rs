//! Plan run and node attempt spans. A Plan's run span ids derive from its id,
//! so dispatch tasks and restarts reattach to the same tree.
use std::sync::Arc;

use rushdino_agent::{
    tracing::{
        control, hooks, Attribution, FailureClass, LlmCall, ModelIdentity, Purpose, SpanFinish,
        SpanKind, SpanStart, SpanStatus, TraceContext, TraceStore,
    },
    AgentEngine,
};
use serde_json::json;
use sqlx::{Row, SqlitePool};

use super::plan_store::graph::GraphLaunch;

pub(crate) fn trace_id(plan_id: &str) -> String {
    format!("trace_{plan_id}")
}

fn run_span_id(plan_id: &str) -> String {
    format!("plan_run_{plan_id}")
}

/// A `control` Span for a Plan pause, under the Plan's run span once it exists.
pub(super) async fn record_pause_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    plan_id: &str,
    reason: &str,
) -> rushdino_common::Result<()> {
    let run_span = run_span_id(plan_id);
    let has_run: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM trace_spans WHERE span_id = ?)")
            .bind(&run_span)
            .fetch_one(&mut **tx)
            .await?;
    control::record(
        &mut **tx,
        control::ControlSpan {
            name: "plan_paused",
            reason,
            parent: has_run.then(|| (trace_id(plan_id), run_span)),
            attribution: Attribution {
                plan_id: Some(plan_id.to_owned()),
                ..Default::default()
            },
            attributes: json!({"planId": plan_id}),
        },
    )
    .await
}

pub(super) async fn open_attempt(
    pool: &SqlitePool,
    engine: &AgentEngine,
    launch: &GraphLaunch,
) -> Arc<TraceContext> {
    let identity = ModelIdentity {
        provider: engine.plan_provider().to_owned(),
        model: launch.model.clone(),
        auth_method: engine.trace_identity().auth_method,
    };
    let cron = cron_source(pool, &launch.plan_id).await;
    let mut attributes = json!({"planId": launch.plan_id});
    let name = match &cron {
        Some(cron) => {
            attributes["cronJobId"] = json!(cron.job_id);
            attributes["cronJobName"] = json!(cron.job_name);
            attributes["cronRunId"] = json!(cron.run_id);
            format!("cron: {}", cron.job_name)
        }
        None => "plan_run".to_owned(),
    };
    let plan_run = TraceContext::root(
        engine.trace_store().clone(),
        trace_id(&launch.plan_id),
        identity,
        SpanStart {
            span_id: Some(run_span_id(&launch.plan_id)),
            input_excerpt: Some(&launch.objective),
            attributes: Some(attributes),
            attribution: Attribution {
                plan_id: Some(launch.plan_id.clone()),
                cron_job_id: cron.map(|cron| cron.job_id),
                ..Default::default()
            },
            ..SpanStart::new(SpanKind::PlanRun, &name)
        },
    );
    plan_run.store.reopen(&plan_run.span_id);
    plan_run.child(SpanStart {
        span_id: Some(launch.attempt_id.clone()),
        input_excerpt: Some(&launch.node.instructions),
        attributes: Some(json!({"nodeId": launch.node.id, "revisionId": launch.revision_id})),
        attribution: Attribution {
            node_attempt_id: Some(launch.attempt_id.clone()),
            agent_id: launch.node.agent_id.clone(),
            ..Default::default()
        },
        ..SpanStart::new(SpanKind::NodeAttempt, &launch.node.id)
    })
}

struct CronSource {
    job_id: String,
    job_name: String,
    run_id: String,
}

/// The cron job whose run admitted this Plan, if any.
async fn cron_source(pool: &SqlitePool, plan_id: &str) -> Option<CronSource> {
    let row = sqlx::query(
        "SELECT r.id AS run_id, j.id AS job_id, j.name AS job_name FROM works w \
         JOIN cron_job_runs r ON r.id = json_extract(w.admission_json, '$.sourceRunId') \
         JOIN cron_jobs j ON j.id = r.job_id WHERE w.work_id = ?",
    )
    .bind(plan_id)
    .fetch_optional(pool)
    .await;
    match row {
        Ok(row) => row.map(|row| CronSource {
            job_id: row.get("job_id"),
            job_name: row.get("job_name"),
            run_id: row.get("run_id"),
        }),
        Err(err) => {
            tracing::warn!("plan run cron lookup failed: {err}");
            None
        }
    }
}

pub(super) fn purpose(launch: &GraphLaunch) -> Purpose {
    if launch.node.id == "__verify" {
        Purpose::Verifier
    } else {
        Purpose::PlanNode
    }
}

pub(super) enum AttemptEnd<'a> {
    NoLaunch(&'a str),
    Killed,
    Returned,
    ProviderFailed(&'a str),
    TimedOut(&'a str, LlmCall),
}

/// Closes the attempt span from the committed attempt row; the dispatcher's
/// branch decides the failure class.
pub(super) async fn close_attempt(
    pool: &SqlitePool,
    attempt: &Arc<TraceContext>,
    end: AttemptEnd<'_>,
) {
    let row = sqlx::query("SELECT status, error FROM workflow_attempts WHERE attempt_id = ?")
        .bind(&attempt.span_id)
        .fetch_optional(pool)
        .await;
    let (status, error): (String, Option<String>) = match row {
        Ok(Some(row)) => (row.get("status"), row.get("error")),
        Ok(None) => ("failed".into(), None),
        Err(err) => {
            tracing::warn!("plan attempt trace lookup failed: {err}");
            ("failed".into(), None)
        }
    };
    match end {
        AttemptEnd::TimedOut(message, call) => {
            hooks::note_llm_err(Some(attempt), &call, message);
            attempt.finish_error(Some(message));
        }
        AttemptEnd::ProviderFailed(message) => attempt.finish_error(Some(message)),
        AttemptEnd::NoLaunch(reason) if reason == "pinned_provider_unavailable" => attempt.finish(
            SpanStatus::Error,
            Some(FailureClass::ProviderError),
            None,
            Some(reason),
        ),
        AttemptEnd::NoLaunch(reason) => attempt.finish_error(Some(reason)),
        AttemptEnd::Killed => attempt.finish(
            SpanStatus::Error,
            Some(FailureClass::Killed),
            None,
            error.as_deref(),
        ),
        AttemptEnd::Returned if status == "succeeded" => attempt.finish_ok(None),
        AttemptEnd::Returned => attempt.finish_error(error.as_deref()),
    }
}

/// Closes running Plan run spans whose Plan settled. Waits for open attempt
/// spans so the run can point at the attempt that failed it.
pub(super) async fn close_settled_runs(pool: &SqlitePool, store: &Arc<TraceStore>) {
    let rows = match sqlx::query(
        "SELECT s.span_id, s.started_at, w.state, w.reason FROM trace_spans s \
         JOIN works w ON w.work_id = s.plan_id \
         WHERE s.kind = 'plan_run' AND s.status = 'running' \
         AND w.state IN ('completed', 'failed', 'cancelled', 'unknown') \
         AND NOT EXISTS (SELECT 1 FROM trace_spans c WHERE c.parent_span_id = s.span_id AND c.status = 'running')",
    )
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(err) => {
            tracing::warn!("plan run trace sweep failed: {err}");
            return;
        }
    };
    for row in rows {
        let span_id: String = row.get("span_id");
        let state: String = row.get("state");
        let reason: String = row.get("reason");
        let duration_ms = chrono::DateTime::parse_from_rfc3339(&row.get::<String, _>("started_at"))
            .map(|started| {
                (chrono::Utc::now() - started.with_timezone(&chrono::Utc)).num_milliseconds()
            })
            .unwrap_or(0);
        if state == "completed" {
            store.finish(SpanFinish {
                span_id,
                epoch_id: None,
                status: SpanStatus::Ok,
                failure_class: None,
                caused_by: None,
                attributes: None,
                output_excerpt: Some(reason),
                duration_ms,
            });
            continue;
        }
        let cause = sqlx::query(
            "SELECT span_id, failure_class FROM trace_spans \
             WHERE parent_span_id = ? AND status = 'error' ORDER BY started_at DESC LIMIT 1",
        )
        .bind(&span_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
        let cause_class = cause
            .as_ref()
            .and_then(|row| row.get::<Option<String>, _>("failure_class"))
            .and_then(|class| {
                FailureClass::ALL
                    .into_iter()
                    .find(|known| known.as_str() == class)
            });
        store.finish(SpanFinish {
            span_id,
            epoch_id: None,
            status: SpanStatus::Error,
            failure_class: reason_class(&reason).or(cause_class),
            caused_by: cause.map(|row| row.get("span_id")),
            attributes: None,
            output_excerpt: Some(format!("{state}: {reason}")),
            duration_ms,
        });
    }
}

fn reason_class(reason: &str) -> Option<FailureClass> {
    match reason {
        "node_attempt_limit_reached" => Some(FailureClass::RetriesExhausted),
        "deadline_expired" => Some(FailureClass::Timeout),
        "cancelled_by_operator" => Some(FailureClass::Cancelled),
        "kill_switch" => Some(FailureClass::Killed),
        "budget_exhausted" | "budget_exceeded" => Some(FailureClass::BudgetExceeded),
        _ => None,
    }
}

/// Attempt spans left running by a restart; their attempts were settled by recovery.
pub(super) async fn close_interrupted_attempts(pool: &SqlitePool, store: &Arc<TraceStore>) {
    let rows = match sqlx::query(
        "SELECT s.span_id, s.trace_id FROM trace_spans s \
         JOIN workflow_attempts a ON a.attempt_id = s.span_id \
         WHERE s.kind = 'node_attempt' AND s.status = 'running' AND a.status <> 'running'",
    )
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(err) => {
            tracing::warn!("plan attempt trace recovery failed: {err}");
            return;
        }
    };
    for row in rows {
        TraceContext::attach(
            store.clone(),
            row.get::<String, _>("trace_id"),
            row.get::<String, _>("span_id"),
            SpanKind::NodeAttempt,
            ModelIdentity::default(),
            Attribution::default(),
        )
        .finish(
            SpanStatus::Error,
            None,
            None,
            Some("server restarted before result commit"),
        );
    }
}
