//! Conservative before/after measurements for applied learning changes.
use serde::Serialize;
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub tasks: i64,
    pub tokens: Option<f64>,
    pub cost_usd: Option<f64>,
    pub correction_rate: Option<f64>,
    pub feedback_tasks: i64,
    pub signal_rate: Option<f64>,
    pub duration_ms: Option<f64>,
}

struct Task {
    tokens: Option<i64>,
    cost: Option<i64>,
    duration: Option<i64>,
    feedback: String,
    signal: bool,
}

fn average(values: impl Iterator<Item = Option<f64>>, count: usize) -> Option<f64> {
    let values: Option<Vec<_>> = values.collect();
    (count > 0).then_some(())?;
    Some(values?.iter().sum::<f64>() / count as f64)
}

fn summarize(tasks: &[Task]) -> Sample {
    let n = tasks.len();
    let feedback_tasks = tasks
        .iter()
        .filter(|t| matches!(t.feedback.as_str(), "correction" | "follow_up"))
        .count();
    let corrections = tasks.iter().filter(|t| t.feedback == "correction").count();
    Sample {
        tasks: n as i64,
        tokens: average(tasks.iter().map(|t| t.tokens.map(|v| v as f64)), n),
        cost_usd: average(
            tasks.iter().map(|t| t.cost.map(|v| v as f64 / 1_000_000.0)),
            n,
        ),
        duration_ms: average(tasks.iter().map(|t| t.duration.map(|v| v as f64)), n),
        feedback_tasks: feedback_tasks as i64,
        correction_rate: (feedback_tasks > 0).then(|| corrections as f64 / feedback_tasks as f64),
        signal_rate: average(
            tasks.iter().map(|t| Some(if t.signal { 1.0 } else { 0.0 })),
            n,
        ),
    }
}

/// Compare equally sized recent completed or failed tasks for the same bot, model and workload.
/// Tasks spanning the application time cannot be attributed to either side.
pub async fn samples(
    pool: &SqlitePool,
    issue_id: &str,
) -> rushdino_common::Result<(Sample, Sample)> {
    // A linked change came from a retired memory store: which tasks saw it is no longer known,
    // so it must not silently fall back to an unexposed cohort.
    let linked: Option<bool> =
        sqlx::query_scalar("SELECT change_id IS NOT NULL FROM dream_issues WHERE id=?1")
            .bind(issue_id)
            .fetch_optional(pool)
            .await?;
    if linked == Some(true) {
        return Ok(Default::default());
    }
    let rows = sqlx::query("SELECT * FROM (SELECT i.detector,t.task_id,t.total_tokens,t.cost_micro_usd,t.duration_ms,t.feedback, \
        EXISTS(SELECT 1 FROM dream_task_signals s WHERE s.task_id=t.task_id AND s.detector=i.detector AND s.signature=i.signature) AS signal, \
        CASE WHEN julianday(t.ended_at) < julianday(i.applied_at) THEN 0 ELSE 1 END AS side, \
        ROW_NUMBER() OVER (PARTITION BY CASE WHEN julianday(t.ended_at)<julianday(i.applied_at) THEN 0 ELSE 1 END ORDER BY julianday(t.started_at) DESC,t.task_id DESC) AS rn \
        FROM dream_issues i JOIN dream_tasks t ON t.agent_id=i.agent_id AND t.model=i.model AND t.cohort=i.cohort \
        WHERE i.id=?1 AND i.applied_at IS NOT NULL AND t.status IN ('completed','failed') AND t.model IS NOT NULL AND t.model != '' AND t.cohort IS NOT NULL AND t.cohort != '' \
        AND (julianday(t.ended_at)<julianday(i.applied_at) OR julianday(t.started_at)>julianday(i.applied_at)) \
        ) WHERE rn<=20 ORDER BY side,rn")
        .bind(issue_id).fetch_all(pool).await?;
    let correction = rows
        .first()
        .is_some_and(|r| r.get::<&str, _>("detector") == "correction");
    let mut before = Vec::new();
    let mut after = Vec::new();
    for row in rows {
        let side: i64 = row.try_get("side")?;
        let target = if side == 0 { &mut before } else { &mut after };
        if target.len() >= 20 {
            continue;
        }
        target.push(Task {
            tokens: row.try_get("total_tokens")?,
            cost: row.try_get("cost_micro_usd")?,
            duration: row.try_get("duration_ms")?,
            feedback: row.try_get("feedback")?,
            signal: row.try_get::<i64, _>("signal")? != 0,
        });
    }
    let n = before.len().min(after.len());
    before.truncate(n);
    after.truncate(n);
    let (mut before, mut after) = (summarize(&before), summarize(&after));
    if correction {
        before.signal_rate = before.correction_rate;
        after.signal_rate = after.correction_rate;
    }
    Ok((before, after))
}

#[cfg(test)]
#[path = "impact_tests.rs"]
mod tests;
