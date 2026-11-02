use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};

use rushdino_common::Result;

use super::retention::percentile;

pub type Counts = BTreeMap<String, i64>;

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
    pub fn merge(&mut self, other: &PurposeTotals) {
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

/// Which spans and rollups to read. `from`/`to` are UTC RFC 3339 instants or
/// `YYYY-MM-DD` days (`to` exclusive); rollups match by day. `purposes`
/// narrows `llm_call` rows only.
#[derive(Debug, Default, Clone)]
pub struct RollupFilter {
    pub from: Option<String>,
    pub to: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub epoch_id: Option<String>,
    pub conversation_id: Option<String>,
    pub purposes: Vec<String>,
    /// Narrows to these conversations when set.
    pub conversation_ids: Option<BTreeSet<String>>,
}

impl RollupFilter {
    fn keeps(&self, dims: &Dims) -> bool {
        let purpose = dims.kind != "llm_call"
            || self.purposes.is_empty()
            || self.purposes.contains(&dims.purpose);
        purpose
            && self
                .conversation_ids
                .as_ref()
                .is_none_or(|ids| ids.contains(&dims.conversation_id))
    }
}

/// Rollup key; unattributed dimensions are ''.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dims {
    pub day: String,
    pub project_id: String,
    pub agent_id: String,
    pub provider: String,
    pub model: String,
    pub epoch_id: String,
    pub conversation_id: String,
    pub kind: String,
    /// Purpose of an `llm_call`, tool name of a `tool_call`.
    pub purpose: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Latency {
    pub p50_ms: Option<i64>,
    pub p95_ms: Option<i64>,
    pub p99_ms: Option<i64>,
    /// Sorted durations; empty for rolled-up rows.
    pub samples: Vec<i64>,
}

/// One day × dimensions of `llm_call` or `tool_call` spans.
#[derive(Debug, Clone)]
pub struct RollupRow {
    pub dims: Dims,
    pub totals: PurposeTotals,
    /// Sum of measured nonnegative integer TTFTs in milliseconds.
    pub ttft_sum_ms: i64,
    /// Number of spans with a measured nonnegative integer TTFT.
    pub ttft_count: i64,
    /// Distinct traces of a row read from detailed spans; `None` once rolled up.
    pub trace_ids: Option<BTreeSet<String>>,
    pub latency: Latency,
}

#[derive(Default)]
struct Bucket {
    totals: PurposeTotals,
    turns: BTreeSet<String>,
    durations: Vec<i64>,
    ttft_sum_ms: i64,
    ttft_count: i64,
}

const SPAN_COLUMNS: &str =
    "substr(started_at, 1, 10) AS day, COALESCE(project_id, '') AS project_id, \
     COALESCE(agent_id, '') AS agent_id, COALESCE(provider, '') AS provider, \
     COALESCE(model, '') AS model, COALESCE(epoch_id, '') AS epoch_id, \
     COALESCE(conversation_id, '') AS conversation_id, kind, name, trace_id, status, \
     failure_class, attributes_json, prompt_tokens, completion_tokens, cache_read_tokens, \
     cache_write_tokens, cost_micro_usd, duration_ms";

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
        if row.get::<String, _>("kind") == "llm_call" {
            if let Some(ttft_ms) = ttft_ms(&attributes["ttftMs"]) {
                self.ttft_sum_ms += ttft_ms;
                self.ttft_count += 1;
            }
        }
        add_counts(
            &mut totals.prompt_breakdown,
            &breakdown_counts(&attributes["promptBreakdown"]),
        );
        totals.result_bytes += attributes["resultBytes"].as_i64().unwrap_or(0);
        if let Some(duration) = row.get::<Option<i64>, _>("duration_ms") {
            self.durations.push(duration);
        }
    }

    fn close(mut self, dims: Dims) -> RollupRow {
        self.totals.turn_count = self.turns.len() as i64;
        self.totals.kind = dims.kind.clone();
        self.totals.epoch_id = dims.epoch_id.clone();
        self.totals.purpose = dims.purpose.clone();
        self.durations.sort_unstable();
        RollupRow {
            dims,
            totals: self.totals,
            ttft_sum_ms: self.ttft_sum_ms,
            ttft_count: self.ttft_count,
            trace_ids: Some(self.turns),
            latency: Latency {
                p50_ms: percentile(&self.durations, 50),
                p95_ms: percentile(&self.durations, 95),
                p99_ms: percentile(&self.durations, 99),
                samples: self.durations,
            },
        }
    }
}

fn attributes_of(row: &SqliteRow) -> serde_json::Value {
    row.get::<Option<String>, _>("attributes_json")
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub(super) fn ttft_ms(value: &serde_json::Value) -> Option<i64> {
    value.as_u64().and_then(|value| i64::try_from(value).ok())
}

fn dims_of(row: &SqliteRow) -> Dims {
    let kind: String = row.get("kind");
    let purpose = match kind.as_str() {
        "tool_call" => row.get("name"),
        _ => attributes_of(row)["purpose"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    };
    Dims {
        day: row.get("day"),
        project_id: row.get("project_id"),
        agent_id: row.get("agent_id"),
        provider: row.get("provider"),
        model: row.get("model"),
        epoch_id: row.get("epoch_id"),
        conversation_id: row.get("conversation_id"),
        kind,
        purpose,
    }
}

fn bucket_rows(rows: &[SqliteRow], filter: Option<&RollupFilter>) -> Vec<RollupRow> {
    let mut buckets: BTreeMap<Dims, Bucket> = BTreeMap::new();
    for row in rows {
        let dims = dims_of(row);
        if filter.is_some_and(|filter| !filter.keeps(&dims)) {
            continue;
        }
        buckets.entry(dims).or_default().add_span(row);
    }
    buckets
        .into_iter()
        .map(|(dims, bucket)| bucket.close(dims))
        .collect()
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
    for RollupRow {
        dims,
        totals,
        ttft_sum_ms,
        ttft_count,
        latency,
        ..
    } in bucket_rows(&rows, None)
    {
        sqlx::query(
            "INSERT INTO trace_purpose_rollups (day, project_id, agent_id, provider, model, epoch_id, \
             conversation_id, kind, purpose, call_count, turn_count, failure_count, \
             failures_by_class_json, prompt_tokens, completion_tokens, cache_read_tokens, \
             cache_write_tokens, cost_micro_usd, latency_p50_ms, latency_p95_ms, latency_p99_ms, \
             prompt_breakdown_json, result_bytes, ttft_sum_ms, ttft_count, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
             ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
        )
        .bind(dims.day)
        .bind(dims.project_id)
        .bind(dims.agent_id)
        .bind(dims.provider)
        .bind(dims.model)
        .bind(dims.epoch_id)
        .bind(dims.conversation_id)
        .bind(dims.kind)
        .bind(dims.purpose)
        .bind(totals.call_count)
        .bind(totals.turn_count)
        .bind(totals.failure_count)
        .bind(serde_json::to_string(&totals.failures_by_class).unwrap_or_else(|_| "{}".into()))
        .bind(totals.prompt_tokens)
        .bind(totals.completion_tokens)
        .bind(totals.cache_read_tokens)
        .bind(totals.cache_write_tokens)
        .bind(totals.cost_micro_usd)
        .bind(latency.p50_ms)
        .bind(latency.p95_ms)
        .bind(latency.p99_ms)
        .bind(serde_json::to_string(&totals.prompt_breakdown).unwrap_or_else(|_| "{}".into()))
        .bind(totals.result_bytes)
        .bind(ttft_sum_ms)
        .bind(ttft_count)
        .bind(created_at)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

fn parse_counts(raw: &str) -> Counts {
    serde_json::from_str(raw).unwrap_or_default()
}

/// The last day rolled up by retention; days after it are read from detailed spans.
pub async fn watermark(pool: &SqlitePool) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT MAX(day) FROM trace_daily_aggregates")
            .fetch_one(pool)
            .await?,
    )
}

const FILTERS: &str = "AND (?4 IS NULL OR project_id = ?4) AND (?5 IS NULL OR agent_id = ?5) \
     AND (?6 IS NULL OR provider = ?6) AND (?7 IS NULL OR model = ?7) \
     AND (?8 IS NULL OR epoch_id = ?8) AND (?9 IS NULL OR conversation_id = ?9)";

fn bind_filter<'q>(
    query: sqlx::query::Query<'q, Sqlite, sqlx::sqlite::SqliteArguments<'q>>,
    watermark: &Option<String>,
    filter: &RollupFilter,
) -> sqlx::query::Query<'q, Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    query
        .bind(watermark.clone())
        .bind(filter.from.clone())
        .bind(filter.to.clone())
        .bind(filter.project_id.clone())
        .bind(filter.agent_id.clone())
        .bind(filter.provider.clone())
        .bind(filter.model.clone())
        .bind(filter.epoch_id.clone())
        .bind(filter.conversation_id.clone())
}

/// A rolled-up day that `bound` cuts mid-day and whose spans are all still
/// retained, so it can be read from spans instead of its whole-day rollup.
pub(super) async fn partial_day(
    pool: &SqlitePool,
    watermark: &Option<String>,
    bound: &Option<String>,
) -> Result<Option<String>> {
    let (Some(watermark), Some(bound)) = (watermark, bound) else {
        return Ok(None);
    };
    let Some(day) = bound.get(..10).filter(|_| bound.len() > 10) else {
        return Ok(None);
    };
    if day > watermark.as_str() {
        return Ok(None);
    }
    let retained: bool = sqlx::query_scalar(
        "SELECT (SELECT COALESCE(SUM(span_count), 0) FROM trace_daily_aggregates WHERE day = ?1) \
         = (SELECT COUNT(*) FROM trace_spans WHERE substr(started_at, 1, 10) = ?1)",
    )
    .bind(day)
    .fetch_one(pool)
    .await?;
    Ok(retained.then(|| day.to_owned()))
}

/// Rows matching `filter`: rollups up to the last rolled-up day, detailed spans after it.
/// A boundary day cut by `from` or `to` is read from spans while they are retained.
pub async fn rows(pool: &SqlitePool, filter: &RollupFilter) -> Result<Vec<RollupRow>> {
    let watermark = watermark(pool).await?;
    let from_day = partial_day(pool, &watermark, &filter.from).await?;
    let to_day = partial_day(pool, &watermark, &filter.to).await?;
    let rolled_sql = format!(
        "SELECT day, project_id, agent_id, provider, model, epoch_id, conversation_id, kind, \
         purpose, call_count, turn_count, failure_count, failures_by_class_json, prompt_tokens, \
         completion_tokens, cache_read_tokens, cache_write_tokens, cost_micro_usd, latency_p50_ms, \
         latency_p95_ms, latency_p99_ms, prompt_breakdown_json, result_bytes, ttft_sum_ms, ttft_count \
         FROM trace_purpose_rollups WHERE ?1 IS NOT NULL AND day <= ?1 \
         AND (?2 IS NULL OR day >= substr(?2, 1, 10)) \
         AND (?3 IS NULL OR day < ?3 OR (length(?3) > 10 AND day = substr(?3, 1, 10))) {FILTERS} \
         AND (?10 IS NULL OR day <> ?10) AND (?11 IS NULL OR day <> ?11)"
    );
    let rolled = bind_filter(sqlx::query(&rolled_sql), &watermark, filter)
        .bind(from_day.clone())
        .bind(to_day.clone())
        .fetch_all(pool)
        .await?;
    let mut out: Vec<RollupRow> = Vec::new();
    for row in rolled {
        let dims = Dims {
            day: row.get("day"),
            project_id: row.get("project_id"),
            agent_id: row.get("agent_id"),
            provider: row.get("provider"),
            model: row.get("model"),
            epoch_id: row.get("epoch_id"),
            conversation_id: row.get("conversation_id"),
            kind: row.get("kind"),
            purpose: row.get("purpose"),
        };
        if !filter.keeps(&dims) {
            continue;
        }
        out.push(RollupRow {
            ttft_sum_ms: row.get("ttft_sum_ms"),
            ttft_count: row.get("ttft_count"),
            totals: PurposeTotals {
                kind: dims.kind.clone(),
                epoch_id: dims.epoch_id.clone(),
                purpose: dims.purpose.clone(),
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
            },
            dims,
            trace_ids: None,
            latency: Latency {
                p50_ms: row.get("latency_p50_ms"),
                p95_ms: row.get("latency_p95_ms"),
                p99_ms: row.get("latency_p99_ms"),
                samples: Vec::new(),
            },
        });
    }

    let detailed_sql = format!(
        "SELECT {SPAN_COLUMNS} FROM trace_spans WHERE kind IN ('llm_call', 'tool_call') \
         AND (?1 IS NULL OR substr(started_at, 1, 10) > ?1 \
              OR substr(started_at, 1, 10) IN (?10, ?11)) \
         AND (?2 IS NULL OR started_at >= ?2) AND (?3 IS NULL OR started_at < ?3) {FILTERS}"
    );
    let detailed = bind_filter(sqlx::query(&detailed_sql), &watermark, filter)
        .bind(from_day)
        .bind(to_day)
        .fetch_all(pool)
        .await?;
    out.extend(bucket_rows(&detailed, Some(filter)));
    Ok(out)
}

/// Totals per Epoch × purpose: rollups up to the last rolled-up day, detailed spans after it.
pub async fn purpose_totals(
    pool: &SqlitePool,
    filter: &RollupFilter,
) -> Result<Vec<PurposeTotals>> {
    type Key = (String, String, String);
    let mut out: BTreeMap<Key, PurposeTotals> = BTreeMap::new();
    let mut traces: BTreeMap<Key, BTreeSet<String>> = BTreeMap::new();
    for row in rows(pool, filter).await? {
        let key = (
            row.dims.kind.clone(),
            row.dims.epoch_id.clone(),
            row.dims.purpose.clone(),
        );
        let mut totals = row.totals;
        if let Some(ids) = row.trace_ids {
            totals.turn_count = 0;
            traces.entry(key.clone()).or_default().extend(ids);
        }
        out.entry(key).or_default().merge(&totals);
    }
    for (key, ids) in traces {
        if let Some(totals) = out.get_mut(&key) {
            totals.turn_count += ids.len() as i64;
        }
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
