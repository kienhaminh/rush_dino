use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};

use rushdino_common::Result;

type Counts = BTreeMap<String, i64>;

/// Sums for one Epoch × purpose (tool name for tool calls).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurposeTotals {
    pub kind: String,
    pub epoch_id: String,
    pub purpose: String,
    pub call_count: i64,
    pub turn_count: i64,
    pub failure_count: i64,
    pub failures_by_class: Counts,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cost_micro_usd: i64,
    pub prompt_breakdown: Counts,
    pub result_bytes: i64,
}

impl PurposeTotals {
    fn merge(&mut self, other: &PurposeTotals) {
        self.call_count += other.call_count;
        self.turn_count += other.turn_count;
        self.failure_count += other.failure_count;
        add_counts(&mut self.failures_by_class, &other.failures_by_class);
        self.prompt_tokens += other.prompt_tokens;
        self.completion_tokens += other.completion_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
        self.cost_micro_usd += other.cost_micro_usd;
        add_counts(&mut self.prompt_breakdown, &other.prompt_breakdown);
        self.result_bytes += other.result_bytes;
    }
}

#[derive(Debug, Default, Clone)]
pub struct RollupFilter {
    pub from_day: Option<String>,
    pub to_day: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
}

#[derive(Default)]
struct Bucket {
    totals: PurposeTotals,
    turns: BTreeSet<String>,
    durations: Vec<i64>,
}

const SPAN_COLUMNS: &str =
    "substr(started_at, 1, 10) AS day, COALESCE(project_id, '') AS project_id, \
     COALESCE(agent_id, '') AS agent_id, COALESCE(model, '') AS model, \
     COALESCE(epoch_id, '') AS epoch_id, kind, name, trace_id, status, failure_class, \
     attributes_json, prompt_tokens, completion_tokens, cache_read_tokens, cache_write_tokens, \
     cost_micro_usd, duration_ms";

fn add_counts(into: &mut Counts, from: &Counts) {
    for (key, value) in from {
        *into.entry(key.clone()).or_default() += value;
    }
}

fn breakdown_counts(breakdown: &serde_json::Value) -> Counts {
    let mut out = Counts::new();
    for (key, value) in breakdown.as_object().into_iter().flatten() {
        let tokens = value.as_i64().or_else(|| value["total"].as_i64());
        if let Some(tokens) = tokens {
            out.insert(key.clone(), tokens);
        }
    }
    out
}

impl Bucket {
    fn add_span(&mut self, row: &SqliteRow) {
        let totals = &mut self.totals;
        totals.call_count += 1;
        self.turns.insert(row.get("trace_id"));
        if row.get::<String, _>("status") == "error" {
            totals.failure_count += 1;
            let class: Option<String> = row.get("failure_class");
            *totals
                .failures_by_class
                .entry(class.unwrap_or_else(|| "unclassified".to_owned()))
                .or_default() += 1;
        }
        let sum = |column: &str| row.get::<Option<i64>, _>(column).unwrap_or(0);
        totals.prompt_tokens += sum("prompt_tokens");
        totals.completion_tokens += sum("completion_tokens");
        totals.cache_read_tokens += sum("cache_read_tokens");
        totals.cache_write_tokens += sum("cache_write_tokens");
        totals.cost_micro_usd += sum("cost_micro_usd");
        let attributes = attributes_of(row);
        add_counts(
            &mut totals.prompt_breakdown,
            &breakdown_counts(&attributes["promptBreakdown"]),
        );
        totals.result_bytes += attributes["resultBytes"].as_i64().unwrap_or(0);
        if let Some(duration) = row.get::<Option<i64>, _>("duration_ms") {
            self.durations.push(duration);
        }
    }

    fn close(mut self) -> (PurposeTotals, Vec<i64>) {
        self.totals.turn_count = self.turns.len() as i64;
        self.durations.sort_unstable();
        (self.totals, self.durations)
    }
}

fn attributes_of(row: &SqliteRow) -> serde_json::Value {
    row.get::<Option<String>, _>("attributes_json")
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Purpose of an `llm_call` span, or the tool name of a `tool_call` span.
fn purpose_of(row: &SqliteRow) -> String {
    match row.get::<String, _>("kind").as_str() {
        "tool_call" => row.get("name"),
        _ => attributes_of(row)["purpose"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    }
}

/// Rolls `llm_call` and `tool_call` spans of the days in `(watermark, today)` into
/// `trace_purpose_rollups`, inside the retention transaction.
pub(super) async fn roll_up(
    tx: &mut Transaction<'_, Sqlite>,
    today: &str,
    watermark: Option<&str>,
    created_at: &str,
) -> Result<()> {
    let rows = sqlx::query(&format!(
        "SELECT {SPAN_COLUMNS} FROM trace_spans WHERE kind IN ('llm_call', 'tool_call') \
         AND substr(started_at, 1, 10) < ?1 AND (?2 IS NULL OR substr(started_at, 1, 10) > ?2)"
    ))
    .bind(today)
    .bind(watermark)
    .fetch_all(&mut **tx)
    .await?;
    type Key = (String, String, String, String, String, String, String);
    let mut buckets: BTreeMap<Key, Bucket> = BTreeMap::new();
    for row in &rows {
        let key = (
            row.get("day"),
            row.get("project_id"),
            row.get("agent_id"),
            row.get("model"),
            row.get("epoch_id"),
            row.get("kind"),
            purpose_of(row),
        );
        buckets.entry(key).or_default().add_span(row);
    }
    for ((day, project, agent, model, epoch, kind, purpose), bucket) in buckets {
        let (totals, durations) = bucket.close();
        sqlx::query(
            "INSERT INTO trace_purpose_rollups (day, project_id, agent_id, model, epoch_id, kind, \
             purpose, call_count, turn_count, failure_count, failures_by_class_json, prompt_tokens, \
             completion_tokens, cache_read_tokens, cache_write_tokens, cost_micro_usd, latency_p50_ms, \
             latency_p95_ms, latency_p99_ms, prompt_breakdown_json, result_bytes, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
             ?19, ?20, ?21, ?22)",
        )
        .bind(day)
        .bind(project)
        .bind(agent)
        .bind(model)
        .bind(epoch)
        .bind(kind)
        .bind(purpose)
        .bind(totals.call_count)
        .bind(totals.turn_count)
        .bind(totals.failure_count)
        .bind(serde_json::to_string(&totals.failures_by_class).unwrap_or_else(|_| "{}".into()))
        .bind(totals.prompt_tokens)
        .bind(totals.completion_tokens)
        .bind(totals.cache_read_tokens)
        .bind(totals.cache_write_tokens)
        .bind(totals.cost_micro_usd)
        .bind(super::retention::percentile(&durations, 50))
        .bind(super::retention::percentile(&durations, 95))
        .bind(super::retention::percentile(&durations, 99))
        .bind(serde_json::to_string(&totals.prompt_breakdown).unwrap_or_else(|_| "{}".into()))
        .bind(totals.result_bytes)
        .bind(created_at)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

fn parse_counts(raw: &str) -> Counts {
    serde_json::from_str(raw).unwrap_or_default()
}

/// Totals per Epoch × purpose: rollups up to the last rolled-up day, detailed spans after it.
pub async fn purpose_totals(
    pool: &SqlitePool,
    filter: &RollupFilter,
) -> Result<Vec<PurposeTotals>> {
    let watermark: Option<String> =
        sqlx::query_scalar("SELECT MAX(day) FROM trace_daily_aggregates")
            .fetch_one(pool)
            .await?;
    let mut out: BTreeMap<(String, String, String), PurposeTotals> = BTreeMap::new();

    let rolled = sqlx::query(
        "SELECT kind, epoch_id, purpose, call_count, turn_count, failure_count, failures_by_class_json, \
         prompt_tokens, completion_tokens, cache_read_tokens, cache_write_tokens, cost_micro_usd, \
         prompt_breakdown_json, result_bytes FROM trace_purpose_rollups \
         WHERE ?1 IS NOT NULL AND day <= ?1 \
         AND (?2 IS NULL OR day >= ?2) AND (?3 IS NULL OR day < ?3) \
         AND (?4 IS NULL OR project_id = ?4) AND (?5 IS NULL OR agent_id = ?5)",
    )
    .bind(&watermark)
    .bind(&filter.from_day)
    .bind(&filter.to_day)
    .bind(&filter.project_id)
    .bind(&filter.agent_id)
    .fetch_all(pool)
    .await?;
    for row in rolled {
        let key = (row.get("kind"), row.get("epoch_id"), row.get("purpose"));
        out.entry(key).or_default().merge(&PurposeTotals {
            call_count: row.get("call_count"),
            turn_count: row.get("turn_count"),
            failure_count: row.get("failure_count"),
            failures_by_class: parse_counts(row.get("failures_by_class_json")),
            prompt_tokens: row.get("prompt_tokens"),
            completion_tokens: row.get("completion_tokens"),
            cache_read_tokens: row.get("cache_read_tokens"),
            cache_write_tokens: row.get("cache_write_tokens"),
            cost_micro_usd: row.get("cost_micro_usd"),
            prompt_breakdown: parse_counts(row.get("prompt_breakdown_json")),
            result_bytes: row.get("result_bytes"),
            ..Default::default()
        });
    }

    let detailed = sqlx::query(&format!(
        "SELECT {SPAN_COLUMNS} FROM trace_spans WHERE kind IN ('llm_call', 'tool_call') \
         AND (?1 IS NULL OR substr(started_at, 1, 10) > ?1) \
         AND (?2 IS NULL OR substr(started_at, 1, 10) >= ?2) \
         AND (?3 IS NULL OR substr(started_at, 1, 10) < ?3) \
         AND (?4 IS NULL OR project_id = ?4) AND (?5 IS NULL OR agent_id = ?5)"
    ))
    .bind(&watermark)
    .bind(&filter.from_day)
    .bind(&filter.to_day)
    .bind(&filter.project_id)
    .bind(&filter.agent_id)
    .fetch_all(pool)
    .await?;
    let mut buckets: BTreeMap<(String, String, String), Bucket> = BTreeMap::new();
    for row in &detailed {
        let key = (row.get("kind"), row.get("epoch_id"), purpose_of(row));
        buckets.entry(key).or_default().add_span(row);
    }
    for (key, bucket) in buckets {
        out.entry(key).or_default().merge(&bucket.close().0);
    }

    Ok(out
        .into_iter()
        .map(|((kind, epoch_id, purpose), totals)| PurposeTotals {
            kind,
            epoch_id,
            purpose,
            ..totals
        })
        .collect())
}
