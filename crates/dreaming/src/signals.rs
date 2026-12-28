//! Bot work intervals reconstructed from persisted request traces.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rushdino_security::SecretRedactor;
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_agent::tracing::usage::USAGE_SPANS;

mod channel;
pub use channel::{ChannelOutcome, TaskChannel};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskTrace {
    pub trace_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<TaskChannel>,
    #[serde(skip)]
    source: Option<channel::Source>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTask {
    pub agent_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<TaskChannel>,
    pub started_at: String,
    pub duration_ms: Option<i64>,
    pub status: String,
    pub total_tokens: Option<i64>,
    pub cost_usd: Option<f64>,
    pub traces: Vec<TaskTrace>,
    pub feedback: String,
    pub signals: Vec<String>,
    pub ended_at: String,
}

struct Interval {
    task: BotTask,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

#[derive(Default)]
struct Usage {
    tokens: Option<i64>,
    cost: Option<i64>,
    unpriced: bool,
}

fn timestamp(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|v| v.with_timezone(&Utc))
}

fn title(excerpt: Option<String>) -> String {
    let text = excerpt.unwrap_or_default();
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return "Bot work".to_owned();
    }
    let mut chars = compact.chars();
    let short: String = chars.by_ref().take(100).collect();
    if chars.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

fn status(run: Option<&str>, span: &str, failure: Option<&str>, ended: bool) -> &'static str {
    match run {
        Some("completed") => "completed",
        Some("failed") => "failed",
        Some("aborted") => "aborted",
        Some("running") => "running",
        Some("queued" | "awaiting_approval" | "awaiting_input") => "waiting",
        Some("blocked") => "blocked",
        Some(_) => "unknown",
        None if ended && matches!(failure, Some("cancelled" | "killed")) => "aborted",
        None if ended && span == "ok" => "completed",
        None if ended && span == "error" => "failed",
        // A root without an end is not proof the process is still alive.
        None => "unknown",
    }
}

fn rank(status: &str) -> u8 {
    match status {
        "running" => 7,
        "blocked" => 6,
        "waiting" => 5,
        "failed" => 4,
        "aborted" => 3,
        "unknown" => 2,
        _ => 1,
    }
}

pub async fn recent(
    pool: &SqlitePool,
    since: &str,
    agent_id: &str,
    redactor: &SecretRedactor,
) -> rushdino_common::Result<Vec<BotTask>> {
    let mut tasks = intervals(pool, since, agent_id).await?;
    channel::enrich(pool, agent_id, &mut tasks, redactor).await?;
    Ok(tasks)
}

async fn intervals(
    pool: &SqlitePool,
    since: &str,
    agent_id: &str,
) -> rushdino_common::Result<Vec<BotTask>> {
    // Group first, then apply the time window. A task can begin before midnight and
    // continue after it. Older peer runs used an unrelated runtime trace ID.
    let mut tx = pool.begin().await?;
    let spans = USAGE_SPANS;
    let rows = sqlx::query(&format!(
        "WITH roots AS ( \
            SELECT trace_id, conversation_id, substr(input_excerpt, 1, 300) AS title, started_at, ended_at, status, failure_class, \
              CASE WHEN json_valid(attributes_json) THEN json_extract(attributes_json, '$.messageId') END AS message_id \
            FROM ({spans}) WHERE kind = 'request' AND parent_span_id IS NULL AND usage_agent_id = ?1 \
         ) SELECT s.*, r.id AS run_id, r.state AS run_state, r.completed_at AS run_end, \
            COALESCE(m.created_at, r.created_at, s.started_at) AS arrival \
         FROM roots s LEFT JOIN bot_messages m ON m.id = s.message_id \
         LEFT JOIN runtime_runs r ON r.id = COALESCE( \
           (SELECT x.id FROM runtime_runs x WHERE x.trace_id = s.trace_id ORDER BY x.created_at DESC LIMIT 1), \
           (SELECT p.run_id FROM peer_inbox_runs p WHERE p.message_id = s.message_id)) \
         ORDER BY julianday(arrival), julianday(s.started_at), s.trace_id",
    )).bind(agent_id).fetch_all(&mut *tx).await?;
    let now = Utc::now();
    let mut intervals: Vec<Interval> = Vec::new();
    for row in rows {
        let started_at: String = row.get("started_at");
        let Some(start) = timestamp(&started_at) else {
            continue;
        };
        let arrival = timestamp(row.get("arrival")).unwrap_or(start).min(start);
        let span_end: Option<&str> = row.get("ended_at");
        let state = status(
            row.get("run_state"),
            row.get("status"),
            row.get("failure_class"),
            span_end.is_some(),
        );
        let end = if matches!(state, "running" | "waiting" | "blocked") {
            now
        } else {
            row.get::<Option<&str>, _>("run_end")
                .or(span_end)
                .and_then(timestamp)
                .unwrap_or(start)
        }
        .max(start);
        let trace = TaskTrace {
            trace_id: row.get("trace_id"),
            title: title(row.get("title")),
            channel: None,
            source: channel::Source::from_row(&row, state),
        };
        // The bot stays awake while a pending request waits for a free execution lane.
        if let Some(current) = intervals.last_mut().filter(|task| arrival <= task.end) {
            current.end = current.end.max(end);
            if start < current.start {
                current.start = start;
                current.task.started_at = started_at;
            }
            if rank(state) > rank(&current.task.status) {
                current.task.status = state.to_owned();
            }
            current.task.traces.push(trace);
        } else {
            intervals.push(Interval {
                start,
                end,
                task: BotTask {
                    agent_id: agent_id.to_owned(),
                    title: trace.title.clone(),
                    channel: None,
                    started_at,
                    duration_ms: None,
                    status: state.to_owned(),
                    total_tokens: None,
                    cost_usd: None,
                    traces: vec![trace],
                    feedback: "unknown".to_owned(),
                    signals: Vec::new(),
                    ended_at: String::new(),
                },
            });
        }
    }
    let since = timestamp(since);
    let mut tasks: Vec<_> = intervals
        .into_iter()
        .rev()
        .filter(|i| since.is_none_or(|cutoff| i.end >= cutoff))
        .take(50)
        .map(|mut i| {
            if i.task.status != "unknown" {
                i.task.duration_ms = Some((i.end - i.start).num_milliseconds());
            }
            i.task.ended_at = i.end.to_rfc3339();
            i.task
        })
        .collect();
    if tasks.is_empty() {
        return Ok(tasks);
    }

    // Only fetch usage for the visible tasks. Each trace can contribute at most once.
    let ids: Vec<_> = tasks
        .iter()
        .flat_map(|t| t.traces.iter().map(|r| &r.trace_id))
        .collect();
    let trace_ids = serde_json::json!(ids).to_string();
    let calls = sqlx::query(&format!(
        "SELECT trace_id, prompt_tokens, completion_tokens, cost_micro_usd, provider, model \
         FROM ({spans}) WHERE trace_id IN (SELECT value FROM json_each(?1)) \
         AND usage_agent_id = ?2 AND kind = 'llm_call'",
    ))
    .bind(&trace_ids)
    .bind(agent_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut usage: HashMap<String, Usage> = HashMap::new();
    for row in calls {
        let entry = usage.entry(row.get("trace_id")).or_default();
        let prompt: Option<i64> = row.get("prompt_tokens");
        let completion: Option<i64> = row.get("completion_tokens");
        let tokens = prompt.unwrap_or(0) + completion.unwrap_or(0);
        if prompt.is_some() || completion.is_some() {
            *entry.tokens.get_or_insert(0) += tokens;
        }
        let cost: Option<i64> = row.get("cost_micro_usd");
        if let Some(cost) = cost.filter(|&c| {
            c != 0
                || tokens == 0
                || rushdino_common::pricing::has_price(
                    row.get::<Option<&str>, _>("provider").unwrap_or_default(),
                    row.get::<Option<&str>, _>("model").unwrap_or_default(),
                )
        }) {
            *entry.cost.get_or_insert(0) += cost;
        } else {
            entry.unpriced = true;
        }
    }
    for task in &mut tasks {
        let mut cost = 0;
        let mut priced = false;
        let mut missing = false;
        for trace in &task.traces {
            if let Some(u) = usage.remove(&trace.trace_id) {
                if let Some(n) = u.tokens {
                    *task.total_tokens.get_or_insert(0) += n;
                }
                if let Some(n) = u.cost {
                    cost += n;
                    priced = true;
                }
                missing |= u.unpriced;
            }
        }
        task.cost_usd = (priced && !missing).then_some(cost as f64 / 1_000_000.0);
    }
    // Enrich all visible tasks together. An unfinished interval may have grown since collection.
    let diagnostics = sqlx::query(
        "SELECT t.task_id,t.feedback,t.trace_ids,s.detector FROM dream_tasks t
         LEFT JOIN dream_task_signals s ON t.task_id=s.task_id AND s.detector<>'exploration'
         WHERE t.task_id IN (SELECT value FROM json_each(?1)) AND t.agent_id=?2
         GROUP BY t.task_id,s.detector ORDER BY t.task_id,s.detector",
    )
    .bind(&trace_ids)
    .bind(agent_id)
    .fetch_all(pool)
    .await?;
    let mut by_task: HashMap<String, &mut BotTask> = tasks
        .iter_mut()
        .filter_map(|t| Some((t.traces.first()?.trace_id.clone(), t)))
        .collect();
    for row in diagnostics {
        let Some(task) = by_task.get_mut(row.get::<&str, _>("task_id")) else {
            continue;
        };
        let Ok(stored) = serde_json::from_str::<Vec<String>>(row.get("trace_ids")) else {
            continue;
        };
        if !stored.iter().eq(task.traces.iter().map(|r| &r.trace_id)) {
            continue;
        }
        task.feedback = row.get("feedback");
        if let Some(d) = row.get::<Option<String>, _>("detector") {
            task.signals.push(d);
        }
    }
    Ok(tasks)
}
