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
    let (before, after, _, _) = issue_samples(pool, issue_id).await?;
    Ok((before, after))
}

async fn issue_samples(
    pool: &SqlitePool,
    issue_id: &str,
) -> rushdino_common::Result<(Sample, Sample, Vec<String>, Vec<String>)> {
    // A linked change with no usable version history must not silently fall back to an
    // unexposed cohort. New guidance has an unexposed baseline; edits need the old wording.
    let change = sqlx::query("SELECT i.change_id,c.operation,c.record_id,r.kind,v.version,v.text,old.text AS previous_text FROM dream_issues i LEFT JOIN dream_changes c ON c.id=i.change_id LEFT JOIN derived_records r ON r.id=c.record_id LEFT JOIN derived_record_versions v ON v.record_id=c.record_id AND v.change_id=c.id LEFT JOIN derived_record_versions old ON old.record_id=v.record_id AND old.version=v.version-1 WHERE i.id=?1")
        .bind(issue_id).fetch_optional(pool).await?;
    let mut guidance = None;
    if let Some(row) = change {
        let change_id: Option<String> = row.try_get("change_id")?;
        if change_id.is_some() {
            let kind: Option<String> = row.try_get("kind")?;
            if kind.as_deref() != Some("guidance") {
                return Ok(Default::default());
            }
            let operation: Option<String> = row.try_get("operation")?;
            let subject: Option<String> = row.try_get("record_id")?;
            let text: Option<String> = row.try_get("text")?;
            let previous: Option<String> = row.try_get("previous_text")?;
            let version: Option<i64> = row.try_get("version")?;
            if let (Some(subject), Some(text), Some(version)) = (subject, text, version) {
                let is_new = operation.as_deref() == Some("add") && version == 1;
                if !is_new && previous.is_none() {
                    return Ok(Default::default());
                }
                guidance = Some((
                    subject,
                    previous.map(|s| rushdino_common::digest::sha256_hex(s.as_bytes())),
                    rushdino_common::digest::sha256_hex(text.as_bytes()),
                    is_new,
                ));
            } else {
                return Ok(Default::default());
            }
        }
    }
    let rows = sqlx::query("SELECT * FROM (SELECT i.detector,t.task_id,t.total_tokens,t.cost_micro_usd,t.duration_ms,t.feedback, \
        EXISTS(SELECT 1 FROM dream_task_signals s WHERE s.task_id=t.task_id AND s.detector=i.detector AND s.signature=i.signature) AS signal, \
        CASE WHEN julianday(t.ended_at) < julianday(i.applied_at) THEN 0 ELSE 1 END AS side, \
        ROW_NUMBER() OVER (PARTITION BY CASE WHEN julianday(t.ended_at)<julianday(i.applied_at) THEN 0 ELSE 1 END ORDER BY julianday(t.started_at) DESC,t.task_id DESC) AS rn \
        FROM dream_issues i JOIN dream_tasks t ON t.agent_id=i.agent_id AND t.model=i.model AND t.cohort=i.cohort \
        WHERE i.id=?1 AND i.applied_at IS NOT NULL AND t.status IN ('completed','failed') AND t.model IS NOT NULL AND t.model != '' AND t.cohort IS NOT NULL AND t.cohort != '' \
        AND (julianday(t.ended_at)<julianday(i.applied_at) OR julianday(t.started_at)>julianday(i.applied_at)) \
        AND (?2 IS NULL OR (CASE WHEN julianday(t.ended_at)<julianday(i.applied_at) THEN \
          ((?5=1 AND NOT EXISTS(SELECT 1 FROM json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE e.kind='guidance' AND e.subject=?2)) OR \
           (?5=0 AND EXISTS(SELECT 1 FROM json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE e.kind='guidance' AND e.subject=?2 AND e.version=?3) AND NOT EXISTS(SELECT 1 FROM json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE e.kind='guidance' AND e.subject=?2 AND e.version<>?3))) \
          ELSE (EXISTS(SELECT 1 FROM json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE e.kind='guidance' AND e.subject=?2 AND e.version=?4) AND NOT EXISTS(SELECT 1 FROM json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE e.kind='guidance' AND e.subject=?2 AND e.version<>?4)) END)) \
        ) WHERE rn<=20 ORDER BY side,rn")
        .bind(issue_id).bind(guidance.as_ref().map(|g| &g.0)).bind(guidance.as_ref().and_then(|g| g.1.as_ref())).bind(guidance.as_ref().map(|g| &g.2)).bind(guidance.as_ref().is_some_and(|g| g.3)).fetch_all(pool).await?;
    let correction = rows
        .first()
        .is_some_and(|r| r.get::<&str, _>("detector") == "correction");
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut before_ids = Vec::new();
    let mut after_ids = Vec::new();
    for row in rows {
        let side: i64 = row.try_get("side")?;
        let target = if side == 0 { &mut before } else { &mut after };
        if target.len() >= 20 {
            continue;
        }
        let ids = if side == 0 {
            &mut before_ids
        } else {
            &mut after_ids
        };
        ids.push(row.try_get("task_id")?);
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
    before_ids.truncate(n);
    after_ids.truncate(n);
    Ok((before, after, before_ids, after_ids))
}

/// Pair exposed revisions only within the same bot, model and workload.
pub(super) async fn skill_samples(
    pool: &SqlitePool,
    proposal_id: &str,
) -> rushdino_common::Result<(Sample, Sample, Vec<String>, Vec<String>)> {
    let rows = sqlx::query("WITH eligible AS ( \
        SELECT t.*, CASE WHEN julianday(t.ended_at)<julianday(p.applied_at) THEN 0 ELSE 1 END AS side \
        FROM dream_skill_proposals p JOIN dream_skill_versions v ON v.proposal_id=p.id \
        JOIN dream_tasks t ON t.model<>'' AND t.cohort<>'' \
        WHERE p.id=?1 AND p.applied_at IS NOT NULL AND v.before_hash<>v.after_hash \
        AND t.status IN ('completed','failed') AND t.feedback IN ('correction','follow_up') \
        AND (julianday(t.ended_at)<julianday(p.applied_at) OR julianday(t.started_at)>julianday(p.applied_at)) \
        AND EXISTS(SELECT 1 FROM json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE e.kind='skill' AND e.subject=v.skill AND e.version=CASE WHEN julianday(t.ended_at)<julianday(p.applied_at) THEN v.before_hash ELSE v.after_hash END) \
        AND NOT EXISTS(SELECT 1 FROM json_each(t.trace_ids) j JOIN dream_exposures e ON e.trace_id=j.value AND e.agent_id=t.agent_id WHERE e.kind='skill' AND e.subject=v.skill AND e.version<>CASE WHEN julianday(t.ended_at)<julianday(p.applied_at) THEN v.before_hash ELSE v.after_hash END) \
        ), ranked AS (SELECT *, ROW_NUMBER() OVER(PARTITION BY agent_id,model,cohort,side ORDER BY julianday(started_at) DESC,task_id DESC) AS rn FROM eligible) \
        SELECT b.task_id AS before_id,b.total_tokens AS before_tokens,b.cost_micro_usd AS before_cost,b.duration_ms AS before_duration,b.feedback AS before_feedback,b.status AS before_status, \
        a.task_id AS after_id,a.total_tokens AS after_tokens,a.cost_micro_usd AS after_cost,a.duration_ms AS after_duration,a.feedback AS after_feedback,a.status AS after_status \
        FROM ranked b JOIN ranked a ON b.agent_id=a.agent_id AND b.model=a.model AND b.cohort=a.cohort AND b.rn=a.rn AND a.side=1 \
        WHERE b.side=0 ORDER BY julianday(a.started_at) DESC,a.task_id DESC LIMIT 20")
        .bind(proposal_id).fetch_all(pool).await?;
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut before_ids = Vec::new();
    let mut after_ids = Vec::new();
    for row in rows {
        for (prefix, tasks, ids) in [
            ("before", &mut before, &mut before_ids),
            ("after", &mut after, &mut after_ids),
        ] {
            ids.push(row.try_get::<String, _>(format!("{prefix}_id").as_str())?);
            tasks.push(Task {
                tokens: row.try_get(format!("{prefix}_tokens").as_str())?,
                cost: row.try_get(format!("{prefix}_cost").as_str())?,
                duration: row.try_get(format!("{prefix}_duration").as_str())?,
                feedback: row.try_get(format!("{prefix}_feedback").as_str())?,
                signal: row.try_get::<String, _>(format!("{prefix}_status").as_str())? == "failed",
            });
        }
    }
    Ok((summarize(&before), summarize(&after), before_ids, after_ids))
}

/// Refresh only measurements of changes actually applied. Silence is not positive feedback.
pub async fn refresh(pool: &SqlitePool) -> rushdino_common::Result<()> {
    let ids: Vec<(String, String, String,Option<String>)> = sqlx::query_as("SELECT id, detector, applied_at,change_id FROM dream_issues WHERE status IN ('measuring','improved') AND applied_at IS NOT NULL").fetch_all(pool).await?;
    for (id, detector, applied_at, change_id) in ids {
        let (before, after, before_ids, after_ids) = issue_samples(pool, &id).await?;
        let supported = before.tasks >= 5
            && after.tasks >= 5
            && (detector != "correction"
                || (before.feedback_tasks >= 5 && after.feedback_tasks >= 5));
        // A rolling comparison can lose support or return to baseline.
        let threshold = if detector == "correction" { 0.2 } else { 0.3 };
        let status = match before.signal_rate.zip(after.signal_rate) {
            Some((b, a)) if supported && a - b + f64::EPSILON >= threshold => "reopened",
            Some((b, a)) if supported && b - a + f64::EPSILON >= threshold => "improved",
            _ => "measuring",
        };
        sqlx::query("UPDATE dream_issues SET status=?2, priority=CASE WHEN ?2='reopened' THEN 0 ELSE priority END, updated_at=?3 WHERE id=?1 AND status IN ('measuring','improved') AND status<>?2 AND applied_at=?4")
                .bind(&id).bind(status).bind(chrono::Utc::now().to_rfc3339()).bind(&applied_at).execute(pool).await?;
        if let Some(change) = change_id {
            // Keep a decision history even if a later review reuses this issue.
            let outcome = match status {
                "improved" => "confirmed",
                "reopened" => "regressed",
                _ => "measuring",
            };
            let savings = before
                .cost_usd
                .zip(after.cost_usd)
                .filter(|_| outcome == "confirmed")
                .map(|(b, a)| (b - a) * after.tasks as f64);
            let data = serde_json::json!({"issueId":id,"before":before,"after":after,
                "beforeTaskIds":before_ids,"afterTaskIds":after_ids,
                "observedTasks":after.tasks,"savingsUsd":savings});
            sqlx::query("INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
              SELECT c.id,c.dream_id,?2,?3,?4,?5 FROM dream_changes c
              JOIN dream_proposals p ON p.id=c.id AND p.kind='guidance'
              JOIN dream_issues i ON i.id=?6 AND i.change_id=c.id AND i.applied_at=?7 AND i.status=?8
              WHERE c.id=?1 AND c.undone_at IS NULL AND c.status IN ('applied','approved')
                AND EXISTS(SELECT 1 FROM dream_proposal_events e WHERE e.id=(SELECT MAX(id) FROM dream_proposal_events WHERE proposal_id=c.id)
                    AND (e.status<>?2 OR e.data_json<>?5))")
                .bind(change).bind(outcome).bind(format!("Matched task comparison for {detector}"))
                .bind(chrono::Utc::now().to_rfc3339()).bind(data.to_string()).bind(&id).bind(applied_at).bind(status).execute(pool).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "impact_tests.rs"]
mod tests;
