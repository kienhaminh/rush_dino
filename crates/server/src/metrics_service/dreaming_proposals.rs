//! Read-only proposal history. Evidence is rechecked on every read.
use crate::state::AppState;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    id: String,
    kind: String,
    subject: String,
    status: String,
    created_at: String,
    reason: Option<String>,
    cost_usd: Option<f64>,
    tokens: Option<i64>,
    observed_tasks: i64,
    savings_usd: Option<f64>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    status: String,
    reason: Option<String>,
    created_at: String,
    dream_id: Option<String>,
    data: Value,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    proposal: Proposal,
    before: Option<String>,
    after: Option<String>,
    diff: Option<String>,
    evidence_ids: Vec<String>,
    events: Vec<Event>,
    redacted: bool,
}
#[derive(Deserialize)]
pub struct PageQuery {
    pub before: Option<String>,
    pub limit: Option<i64>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    proposals: Vec<Proposal>,
    next_before: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Learning {
    confirmed: i64,
    estimated_savings_usd: Option<f64>,
    net_savings_usd: Option<f64>,
    calibration: Option<String>,
}

async fn is_visible(
    pool: &SqlitePool,
    evidence: &str,
    redacted: bool,
) -> Result<(bool, Vec<String>)> {
    let Ok(ids) = serde_json::from_str::<Vec<String>>(evidence) else {
        return Ok((false, vec![]));
    };
    if redacted || ids.is_empty() || ids.iter().any(|id| id.is_empty()) {
        return Ok((false, vec![]));
    }
    for id in &ids {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM shareable_observations WHERE id=?1)")
                .bind(id)
                .fetch_one(pool)
                .await?;
        if !exists {
            return Ok((false, vec![]));
        }
    }
    Ok((true, ids))
}

const SELECT: &str = "SELECT p.*, e.status AS event_status,e.reason AS event_reason,e.data_json AS event_data, (SELECT CASE WHEN COUNT(tokens)=COUNT(*) THEN SUM(tokens) END FROM dream_proposal_usage u WHERE u.proposal_id=p.id) AS tokens, (SELECT CASE WHEN COUNT(*)>0 AND COUNT(cost_micro_usd)=COUNT(*) THEN SUM(cost_micro_usd)/1000000.0 END FROM dream_proposal_usage u WHERE u.proposal_id=p.id) AS cost FROM dream_proposals p LEFT JOIN dream_proposal_events e ON e.id=(SELECT MAX(id) FROM dream_proposal_events WHERE proposal_id=p.id)";

fn clean(state: &AppState, text: &str) -> String {
    state.runtime.redactor().redact(text)
}
fn clean_option(state: &AppState, text: Option<String>) -> Option<String> {
    text.map(|s| clean(state, &s))
}
fn event_data(raw: Option<String>) -> Value {
    raw.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

async fn from_row(
    state: &AppState,
    row: &sqlx::sqlite::SqliteRow,
) -> Result<(Proposal, bool, Vec<String>)> {
    let evidence: String = row.try_get("evidence_json")?;
    let (visible, ids) = is_visible(
        state.pool().as_ref(),
        &evidence,
        row.try_get::<i64, _>("redacted")? != 0,
    )
    .await?;
    let data = if visible {
        event_data(row.try_get("event_data")?)
    } else {
        Value::Null
    };
    let status: Option<String> = row.try_get("event_status")?;
    let subject: String = row.try_get("subject")?;
    let proposal = Proposal {
        id: clean(state, &row.try_get::<String, _>("id")?),
        kind: clean(state, &row.try_get::<String, _>("kind")?),
        subject: if visible {
            clean(state, &subject)
        } else {
            "[redacted]".into()
        },
        status: clean(state, status.as_deref().unwrap_or("proposed")),
        created_at: row.try_get("created_at")?,
        reason: if visible {
            clean_option(state, row.try_get("event_reason")?)
        } else {
            None
        },
        cost_usd: row.try_get("cost")?,
        tokens: row.try_get("tokens")?,
        observed_tasks: data
            .get("observedTasks")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
        savings_usd: data
            .get("savingsUsd")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite()),
    };
    Ok((
        proposal,
        visible,
        ids.into_iter().map(|id| clean(state, &id)).collect(),
    ))
}

pub(super) async fn window(
    state: &AppState,
    since: &str,
    until: &str,
    dream_cost: Option<f64>,
) -> Result<(Learning, Vec<Proposal>)> {
    let pool = state.pool();
    // A task shared by multiple interventions cannot be credited in full to each.
    // Withhold a total when attribution is ambiguous or prices are incomplete.
    let totals=sqlx::query("WITH measured AS (
        SELECT e.data_json AS data FROM dream_proposals p JOIN dream_proposal_events e
        ON e.id=(SELECT MAX(id) FROM dream_proposal_events WHERE proposal_id=p.id)
        WHERE e.status='confirmed' AND julianday(p.created_at)>=julianday(?1) AND julianday(p.created_at)<julianday(?2)
      ), tasks AS (SELECT j.value FROM measured m,json_each(m.data,'$.afterTaskIds') j)
      SELECT count(*) AS confirmed,
        CASE WHEN count(*)=count(CASE WHEN json_type(data,'$.savingsUsd') IN ('integer','real') THEN 1 END)
        AND NOT EXISTS(SELECT 1 FROM tasks GROUP BY value HAVING count(*)>1)
        THEN SUM(CAST(json_extract(data,'$.savingsUsd') AS REAL)) END AS savings
      FROM measured")
        .bind(since).bind(until).fetch_one(pool.as_ref()).await?;
    let confirmed: i64 = totals.try_get("confirmed")?;
    let gross: Option<f64> = totals
        .try_get::<Option<f64>, _>("savings")?
        .filter(|v| v.is_finite());
    let rows = sqlx::query(&format!("{SELECT} WHERE julianday(p.created_at)>=julianday(?1) AND julianday(p.created_at)<julianday(?2) ORDER BY p.created_at DESC,p.id DESC LIMIT 30"))
        .bind(since).bind(until).fetch_all(pool.as_ref()).await?;
    let mut proposals = Vec::with_capacity(rows.len());
    for row in rows {
        proposals.push(from_row(state, &row).await?.0);
    }
    let calibration: Option<String> =
        sqlx::query_scalar("SELECT status FROM dream_calibration_checks ORDER BY id DESC LIMIT 1")
            .fetch_optional(pool.as_ref())
            .await?;
    Ok((
        Learning {
            confirmed,
            estimated_savings_usd: gross,
            net_savings_usd: gross.zip(dream_cost).map(|(g, c)| g - c),
            calibration,
        },
        proposals,
    ))
}

pub async fn page(state: &AppState, query: PageQuery) -> Result<Page> {
    let pool = state.pool();
    let limit = query.limit.unwrap_or(30).clamp(1, 100);
    let rows = if let Some(before) = query.before {
        let cursor = sqlx::query("SELECT created_at,id FROM dream_proposals WHERE id=?1")
            .bind(before)
            .fetch_optional(pool.as_ref())
            .await?
            .ok_or_else(|| AppError::Validation("invalid proposal cursor".into()))?;
        sqlx::query(&format!("{SELECT} WHERE (p.created_at < ?1 OR (p.created_at=?1 AND p.id<?2)) ORDER BY p.created_at DESC,p.id DESC LIMIT ?3"))
            .bind(cursor.try_get::<String,_>("created_at")?).bind(cursor.try_get::<String,_>("id")?).bind(limit+1).fetch_all(pool.as_ref()).await?
    } else {
        sqlx::query(&format!(
            "{SELECT} ORDER BY p.created_at DESC,p.id DESC LIMIT ?1"
        ))
        .bind(limit + 1)
        .fetch_all(pool.as_ref())
        .await?
    };
    let more = rows.len() > limit as usize;
    let mut proposals = Vec::new();
    for row in rows.iter().take(limit as usize) {
        proposals.push(from_row(state, row).await?.0);
    }
    let next_before = if more {
        proposals.last().map(|p| p.id.clone())
    } else {
        None
    };
    Ok(Page {
        proposals,
        next_before,
    })
}

pub async fn detail(state: &AppState, id: &str) -> Result<Detail> {
    let pool = state.pool();
    let row = sqlx::query(&format!("{SELECT} WHERE p.id=?1"))
        .bind(id)
        .fetch_optional(pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound("dream proposal".into()))?;
    let (proposal, visible, evidence_ids) = from_row(state, &row).await?;
    let before: Option<String> = if visible {
        clean_option(state, row.try_get("before_text")?)
    } else {
        None
    };
    let after: Option<String> = if visible {
        clean_option(state, row.try_get("after_text")?)
    } else {
        None
    };
    let diff: Option<String> = if visible {
        clean_option(state, row.try_get("diff")?).or_else(|| {
            if before.is_none() && after.is_none() {
                return None;
            }
            let mut result = String::new();
            for line in before.as_deref().unwrap_or("").lines() {
                result.push_str("- ");
                result.push_str(line);
                result.push('\n');
            }
            for line in after.as_deref().unwrap_or("").lines() {
                result.push_str("+ ");
                result.push_str(line);
                result.push('\n');
            }
            Some(result)
        })
    } else {
        None
    };
    let rows = sqlx::query("SELECT status,reason,created_at,dream_id,data_json FROM dream_proposal_events WHERE proposal_id=?1 ORDER BY id").bind(id).fetch_all(pool.as_ref()).await?;
    let mut events = Vec::new();
    for row in rows {
        let mut data = if visible {
            event_data(row.try_get("data_json")?)
        } else {
            Value::Null
        };
        // JSON keys can contain secrets too; withhold the whole value if detection fires.
        if state
            .runtime
            .redactor()
            .contains_secret(data.to_string().as_bytes())
        {
            data = Value::Null;
        }
        events.push(Event {
            status: clean(state, &row.try_get::<String, _>("status")?),
            reason: if visible {
                clean_option(state, row.try_get("reason")?)
            } else {
                None
            },
            created_at: row.try_get("created_at")?,
            dream_id: clean_option(state, row.try_get("dream_id")?),
            data,
        });
    }
    Ok(Detail {
        proposal,
        before,
        after,
        diff,
        evidence_ids,
        events,
        redacted: !visible,
    })
}
