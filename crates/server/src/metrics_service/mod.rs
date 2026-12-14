//! Usage, cost, tool quality, prompt cache, and subscription quota metrics services.

pub mod cache;
pub mod compare;
pub mod dreaming;
pub mod prompt_cache;
pub mod services;
pub mod tool_activity;
pub mod tool_optimization;
pub mod tool_quality;
pub(crate) mod work_log;

use std::{
    collections::{BTreeMap, HashMap},
    sync::RwLock,
    time::{Duration as StdDuration, Instant, SystemTime},
};

use chrono::{DateTime, Duration, FixedOffset, NaiveTime, SecondsFormat, TimeZone, Timelike, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection};

use crate::{
    provider_runtime::subscriptions::{self, SubscriptionMetrics},
    state::AppState,
};

const TOP_TOOLS: usize = 10;
pub(crate) const JUDGE_LOW_THRESHOLD: f64 = 0.4;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsQuery {
    pub range: Option<String>,
    pub tz_offset_minutes: Option<i32>,
    pub tool_name: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsTotals {
    pub conversations: i64,
    pub messages: i64,
    pub llm_calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cache_read_tokens: i64,
    pub total_tokens: i64,
    pub estimated_cost_usd: f64,
    pub service_cost_usd: f64,
    pub unpriced_service_requests: i64,
    pub avg_ttft_ms: Option<f64>,
    pub avg_latency_ms: Option<f64>,
    pub runs: i64,
    pub failed_runs: i64,
    pub tool_calls: i64,
    pub tool_errors: i64,
    pub log_errors: i64,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsBucket {
    pub bucket: String,
    pub llm_calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cache_read_tokens: i64,
    pub cost_usd: f64,
    pub avg_ttft_ms: Option<f64>,
    pub avg_latency_ms: Option<f64>,
    pub runs: i64,
    pub failed_runs: i64,
    pub tool_calls: i64,
    pub tool_errors: i64,
    #[serde(skip)]
    latency: Averages,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetrics {
    pub provider: String,
    pub model: String,
    pub calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotMetrics {
    pub agent_id: String,
    pub total_tokens: i64,
    pub turns: Option<i64>,
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolMetrics {
    pub name: String,
    pub calls: i64,
    pub errors: i64,
    pub avg_duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LabelCount {
    pub label: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsResponse {
    pub range: String,
    pub bucket_unit: String,
    pub since: String,
    pub totals: MetricsTotals,
    pub timeline: Vec<MetricsBucket>,
    pub models: Vec<ModelMetrics>,
    pub bots: Vec<BotMetrics>,
    pub tools: Vec<ToolMetrics>,
    pub tool_activity: tool_activity::ToolActivityMetrics,
    pub tool_optimization: tool_optimization::ToolOptimizationMetrics,
    pub tool_quality: tool_quality::ToolQualityMetrics,
    pub services: Vec<services::ServiceMetrics>,
    pub subscriptions: Vec<SubscriptionMetrics>,
    pub run_states: Vec<LabelCount>,
    pub run_kinds: Vec<LabelCount>,
    pub log_levels: Vec<LabelCount>,
    pub cache: cache::CacheMetrics,
}

#[derive(Debug, Default, Clone, Copy)]
struct Averages {
    ttft_sum: i64,
    ttft_count: i64,
    total_sum: i64,
    total_count: i64,
}

impl Averages {
    fn add(&mut self, other: Averages) {
        self.ttft_sum += other.ttft_sum;
        self.ttft_count += other.ttft_count;
        self.total_sum += other.total_sum;
        self.total_count += other.total_count;
    }

    fn ttft(&self) -> Option<f64> {
        average(self.ttft_sum, self.ttft_count)
    }

    fn total(&self) -> Option<f64> {
        average(self.total_sum, self.total_count)
    }
}

fn average(sum: i64, count: i64) -> Option<f64> {
    (count > 0).then(|| sum as f64 / count as f64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BucketUnit {
    Hour,
    Day,
}

impl BucketUnit {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
        }
    }

    pub(crate) fn sql_format(self) -> &'static str {
        match self {
            Self::Hour => "%Y-%m-%dT%H:00",
            Self::Day => "%Y-%m-%d",
        }
    }
}

pub(crate) struct Window {
    pub(crate) unit: BucketUnit,
    pub(crate) since: String,
    pub(crate) until: String,
    pub(crate) until_exclusive: String,
    pub(crate) modifier: String,
    pub(crate) keys: Vec<String>,
}

impl Window {
    pub(crate) fn new(range: &str, offset_minutes: i32, now: DateTime<Utc>) -> Result<Self> {
        let offset = FixedOffset::east_opt(offset_minutes * 60)
            .ok_or_else(|| AppError::Validation("invalid tzOffsetMinutes".into()))?;
        let local = now.with_timezone(&offset);
        let (unit, step, count) = match range {
            "24h" => (BucketUnit::Hour, Duration::hours(1), 24),
            "7d" => (BucketUnit::Day, Duration::days(1), 7),
            "30d" => (BucketUnit::Day, Duration::days(1), 30),
            other => {
                return Err(AppError::Validation(format!(
                    "range must be 24h, 7d or 30d, got {other}"
                )));
            }
        };
        let current = match unit {
            BucketUnit::Hour => local
                .with_minute(0)
                .and_then(|t| t.with_second(0))
                .and_then(|t| t.with_nanosecond(0)),
            BucketUnit::Day => offset
                .from_local_datetime(&local.date_naive().and_time(NaiveTime::MIN))
                .single(),
        }
        .ok_or_else(|| AppError::Validation("cannot floor time window".into()))?;
        let first = current - step * (count - 1);
        let format = unit.sql_format();
        let keys = (0..count)
            .map(|i| (first + step * i).format(format).to_string())
            .collect();
        Ok(Self {
            unit,
            since: first
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Secs, false),
            until: now.to_rfc3339_opts(SecondsFormat::Millis, true),
            // +1s in `+00:00` sorts strictly above all same-second UTC variants (`+00:00`, `.fffZ`, `Z`).
            until_exclusive: (now + Duration::seconds(1))
                .to_rfc3339_opts(SecondsFormat::Secs, false),
            modifier: format!("{offset_minutes} minutes"),
            keys,
        })
    }
}

pub(crate) fn window_start(range: &str, offset_minutes: i32, now: DateTime<Utc>) -> Result<String> {
    Window::new(range, offset_minutes, now).map(|window| window.since)
}

const METRICS_CACHE_TTL: StdDuration = StdDuration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MetricsCacheKey {
    range: String,
    tz_offset_minutes: i32,
    tool_name: Option<String>,
}

type DbWatermark = (i64, i64, i64, i64, i64);

struct CachedMetricsEntry {
    cached_at: Instant,
    metrics_epoch: u64,
    credentials_stamp: Option<(SystemTime, u64)>,
    db_watermark: DbWatermark,
    response: MetricsResponse,
}

async fn read_db_watermark(pool: &sqlx::SqlitePool) -> Result<DbWatermark> {
    let row: DbWatermark = sqlx::query_as(
        "SELECT \
           COALESCE((SELECT head FROM conversation_change_meta WHERE id = 1), 0), \
           COALESCE((SELECT MAX(rowid) FROM tool_invocations), 0), \
           COALESCE((SELECT MAX(rowid) FROM runtime_logs), 0), \
           COALESCE((SELECT MAX(rowid) FROM service_usage), 0), \
           COALESCE((SELECT MAX(rowid) FROM trace_spans), 0)",
    )
    .fetch_one(pool)
    .await?;
    Ok(row)
}

/// 5s TTL in-memory cache for `GET /api/metrics` keyed by `(range, tz_offset, tool_name)`,
/// invalidated immediately when quotas refresh, `credentials.toml` changes, or DB watermarks advance.
#[derive(Default)]
pub struct MetricsCache {
    entries: RwLock<HashMap<MetricsCacheKey, CachedMetricsEntry>>,
}

impl MetricsCache {
    fn get(
        &self,
        key: &MetricsCacheKey,
        metrics_epoch: u64,
        credentials_stamp: Option<(SystemTime, u64)>,
        db_watermark: DbWatermark,
    ) -> Option<MetricsResponse> {
        let guard = self.entries.read().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(key)?;
        if entry.cached_at.elapsed() < METRICS_CACHE_TTL
            && entry.metrics_epoch == metrics_epoch
            && entry.credentials_stamp == credentials_stamp
            && entry.db_watermark == db_watermark
        {
            Some(entry.response.clone())
        } else {
            None
        }
    }

    fn insert(
        &self,
        key: MetricsCacheKey,
        metrics_epoch: u64,
        credentials_stamp: Option<(SystemTime, u64)>,
        db_watermark: DbWatermark,
        response: MetricsResponse,
    ) {
        let mut guard = self.entries.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, entry| entry.cached_at.elapsed() < METRICS_CACHE_TTL);
        guard.insert(
            key,
            CachedMetricsEntry {
                cached_at: Instant::now(),
                metrics_epoch,
                credentials_stamp,
                db_watermark,
                response,
            },
        );
    }
}

pub(crate) async fn collect_metrics(
    state: &AppState,
    query: MetricsQuery,
) -> Result<MetricsResponse> {
    let range = query.range.unwrap_or_else(|| "7d".to_owned());
    let offset = query
        .tz_offset_minutes
        .unwrap_or(0)
        .clamp(-14 * 60, 14 * 60);
    let cache_key = MetricsCacheKey {
        range: range.clone(),
        tz_offset_minutes: offset,
        tool_name: query.tool_name.clone(),
    };
    let pool = state.pool();
    let pool = pool.as_ref();
    let metrics_epoch = state.runtime.metrics_epoch();
    let credentials_stamp = state.config_store().credentials_stamp();
    let db_watermark = read_db_watermark(pool).await?;
    if let Some(cached) =
        state
            .metrics_cache
            .get(&cache_key, metrics_epoch, credentials_stamp, db_watermark)
    {
        return Ok(cached);
    }
    let now = Utc::now();
    let window = Window::new(&range, offset, now)?;
    let unit = window.unit;

    let mut buckets: BTreeMap<String, MetricsBucket> = window
        .keys
        .iter()
        .map(|key| {
            (
                key.clone(),
                MetricsBucket {
                    bucket: key.clone(),
                    ..Default::default()
                },
            )
        })
        .collect();
    let mut totals = MetricsTotals::default();

    let usage_rows = rushdino_agent::tracing::usage::buckets(
        pool,
        &window.since,
        window.unit.sql_format(),
        &window.modifier,
    )
    .await?;

    let bots = rushdino_agent::tracing::usage::bots(pool, &window.since)
        .await?
        .into_iter()
        .map(|bot| BotMetrics {
            agent_id: bot.agent_id,
            total_tokens: bot.total_tokens,
            turns: bot.turns,
            cost_usd: bot.cost_micro_usd.map(|cost| cost as f64 / 1_000_000.0),
        })
        .collect();

    // Run all server metrics queries inside one read transaction so they share a single
    // SQLite snapshot and occupy at most one connection from the pool.
    let mut tx = pool.begin().await?;
    let conn: &mut SqliteConnection = &mut tx;
    let service_rows = services::fetch(conn, &window).await?;
    let run_rows = fetch_runs(conn, &window).await?;
    let tool_timeline_rows = fetch_tool_timeline(conn, &window).await?;
    let conversations = count(conn, "conversations", "created_at", &window).await?;
    let messages = count(conn, "messages", "created_at", &window).await?;
    let (run_states, run_kinds) = group_run_states_and_kinds(conn, &window).await?;
    let log_levels = group(conn, "runtime_logs", "level", "created_at", &window).await?;
    let tools = top_tools(conn, &window).await?;
    let tool_activity = tool_activity::collect(conn, &window, query.tool_name.as_deref()).await?;
    let tool_optimization = tool_optimization::collect(conn, &window).await?;
    let cache = cache::collect(conn, &window.since).await?;
    let tool_quality = tool_quality::collect(conn, &window).await?;
    tx.commit().await?;

    let subscriptions = subscriptions::read_cached(&state.runtime).await?;

    let models = fold_usage(usage_rows, &mut buckets, &mut totals);
    let services = services::apply(service_rows, &mut buckets, &mut totals);
    fold_runs(run_rows, &mut buckets, &mut totals);
    fold_tool_timeline(tool_timeline_rows, &mut buckets, &mut totals);
    totals.conversations = conversations;
    totals.messages = messages;
    totals.log_errors = log_levels
        .iter()
        .filter(|item| item.label.eq_ignore_ascii_case("error"))
        .map(|item| item.count)
        .sum();

    let timeline = buckets
        .into_values()
        .map(|mut bucket| {
            bucket.avg_ttft_ms = bucket.latency.ttft();
            bucket.avg_latency_ms = bucket.latency.total();
            bucket
        })
        .collect();

    let response = MetricsResponse {
        range,
        bucket_unit: unit.as_str().to_owned(),
        since: window.since.clone(),
        totals,
        timeline,
        models,
        bots,
        tools,
        tool_activity,
        tool_optimization,
        tool_quality,
        services,
        subscriptions,
        run_states,
        run_kinds,
        log_levels,
        cache,
    };
    state.metrics_cache.insert(
        cache_key,
        metrics_epoch,
        credentials_stamp,
        db_watermark,
        response.clone(),
    );
    Ok(response)
}

fn fold_usage(
    rows: Vec<rushdino_agent::tracing::usage::UsageBucket>,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) -> Vec<ModelMetrics> {
    let mut models: BTreeMap<(String, String), ModelMetrics> = BTreeMap::new();
    let mut overall = Averages::default();
    for row in rows {
        let key = row.bucket;
        let provider = row.provider;
        let model = row.model;
        let calls = row.calls;
        let prompt = row.prompt;
        let completion = row.completion;
        let cache_read = row.cache_read;
        let latency = Averages {
            total_sum: row.duration_sum,
            total_count: row.duration_count,
            ttft_sum: row.ttft_sum,
            ttft_count: row.ttft_count,
        };
        let cost = row.cost_micro_usd as f64 / 1_000_000.0;

        totals.llm_calls += calls;
        totals.prompt_tokens += prompt;
        totals.completion_tokens += completion;
        totals.cache_read_tokens += cache_read;
        totals.estimated_cost_usd += cost;
        overall.add(latency);

        if let Some(bucket) = buckets.get_mut(&key) {
            bucket.llm_calls += calls;
            bucket.prompt_tokens += prompt;
            bucket.completion_tokens += completion;
            bucket.cache_read_tokens += cache_read;
            bucket.cost_usd += cost;
            bucket.latency.add(latency);
        }

        let entry = models
            .entry((provider.clone(), model.clone()))
            .or_insert_with(|| ModelMetrics {
                provider,
                model,
                calls: 0,
                prompt_tokens: 0,
                completion_tokens: 0,
                total_tokens: 0,
                cost_usd: 0.0,
            });
        entry.calls += calls;
        entry.prompt_tokens += prompt;
        entry.completion_tokens += completion;
        entry.total_tokens += prompt + completion;
        entry.cost_usd += cost;
    }
    totals.total_tokens = totals.prompt_tokens + totals.completion_tokens;
    totals.avg_ttft_ms = overall.ttft();
    totals.avg_latency_ms = overall.total();

    let mut models: Vec<_> = models.into_values().collect();
    models.sort_by_key(|a| std::cmp::Reverse(a.total_tokens));
    models
}

struct RunBucketRow {
    bucket: String,
    runs: i64,
    failed: i64,
}

async fn fetch_runs(conn: &mut SqliteConnection, window: &Window) -> Result<Vec<RunBucketRow>> {
    let rows = sqlx::query(
        "SELECT strftime(?1, created_at, ?2) AS bucket, COUNT(*) AS runs, \
                SUM(state = 'failed') AS failed \
         FROM runtime_runs \
         WHERE created_at >= ?3 AND created_at < ?4 \
         GROUP BY bucket",
    )
    .bind(window.unit.sql_format())
    .bind(&window.modifier)
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| RunBucketRow {
            bucket: row.get("bucket"),
            runs: row.get("runs"),
            failed: row.get("failed"),
        })
        .collect())
}

fn fold_runs(
    rows: Vec<RunBucketRow>,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) {
    for row in rows {
        totals.runs += row.runs;
        totals.failed_runs += row.failed;
        if let Some(bucket) = buckets.get_mut(&row.bucket) {
            bucket.runs += row.runs;
            bucket.failed_runs += row.failed;
        }
    }
}

struct ToolBucketRow {
    bucket: String,
    calls: i64,
    errors: i64,
}

async fn fetch_tool_timeline(
    conn: &mut SqliteConnection,
    window: &Window,
) -> Result<Vec<ToolBucketRow>> {
    let rows = sqlx::query(
        "SELECT strftime(?1, created_at, ?2) AS bucket, COUNT(*) AS calls, \
                SUM(is_error = 1 OR success = 0) AS errors \
         FROM tool_metrics_effective \
         WHERE created_at >= ?3 AND created_at < ?4 \
         GROUP BY bucket",
    )
    .bind(window.unit.sql_format())
    .bind(&window.modifier)
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ToolBucketRow {
            bucket: row.get("bucket"),
            calls: row.get("calls"),
            errors: row.get("errors"),
        })
        .collect())
}

fn fold_tool_timeline(
    rows: Vec<ToolBucketRow>,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) {
    for row in rows {
        totals.tool_calls += row.calls;
        totals.tool_errors += row.errors;
        if let Some(bucket) = buckets.get_mut(&row.bucket) {
            bucket.tool_calls += row.calls;
            bucket.tool_errors += row.errors;
        }
    }
}

async fn top_tools(conn: &mut SqliteConnection, window: &Window) -> Result<Vec<ToolMetrics>> {
    let rows = sqlx::query(
        "SELECT tool_name, COUNT(*) AS calls, SUM(is_error = 1 OR success = 0) AS errors, \
                AVG(duration_ms) AS avg_duration \
         FROM tool_metrics_effective \
         WHERE created_at >= ?1 AND created_at < ?2 \
         GROUP BY tool_name \
         ORDER BY calls DESC, tool_name \
         LIMIT ?3",
    )
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .bind(TOP_TOOLS as i64)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ToolMetrics {
            name: row.get("tool_name"),
            calls: row.get("calls"),
            errors: row.get("errors"),
            avg_duration_ms: row.get("avg_duration"),
        })
        .collect())
}

async fn count(
    conn: &mut SqliteConnection,
    table: &'static str,
    column: &'static str,
    window: &Window,
) -> Result<i64> {
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE {column} >= ?1 AND {column} < ?2");
    Ok(sqlx::query_scalar(&sql)
        .bind(&window.since)
        .bind(&window.until_exclusive)
        .fetch_one(&mut *conn)
        .await?)
}

async fn group_run_states_and_kinds(
    conn: &mut SqliteConnection,
    window: &Window,
) -> Result<(Vec<LabelCount>, Vec<LabelCount>)> {
    let rows = sqlx::query(
        "SELECT state, kind, COUNT(*) AS count FROM runtime_runs \
         WHERE created_at >= ?1 AND created_at < ?2 \
         GROUP BY state, kind",
    )
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_all(&mut *conn)
    .await?;
    let mut state_counts: HashMap<String, i64> = HashMap::new();
    let mut kind_counts: HashMap<String, i64> = HashMap::new();
    for row in rows {
        let state: String = row.get("state");
        let kind: String = row.get("kind");
        let count: i64 = row.get("count");
        *state_counts.entry(state).or_default() += count;
        *kind_counts.entry(kind).or_default() += count;
    }
    let to_sorted = |map: HashMap<String, i64>| {
        let mut items: Vec<LabelCount> = map
            .into_iter()
            .map(|(label, count)| LabelCount { label, count })
            .collect();
        items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
        items
    };
    Ok((to_sorted(state_counts), to_sorted(kind_counts)))
}

async fn group(
    conn: &mut SqliteConnection,
    table: &'static str,
    label: &'static str,
    column: &'static str,
    window: &Window,
) -> Result<Vec<LabelCount>> {
    let sql = format!(
        "SELECT {label} AS label, COUNT(*) AS count FROM {table} \
         WHERE {column} >= ?1 AND {column} < ?2 \
         GROUP BY {label} ORDER BY count DESC, label"
    );
    let rows = sqlx::query(&sql)
        .bind(&window.since)
        .bind(&window.until_exclusive)
        .fetch_all(&mut *conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| LabelCount {
            label: row.get("label"),
            count: row.get("count"),
        })
        .collect())
}

pub(crate) async fn recent_tasks(
    state: &AppState,
    agent_id: &str,
    range: &str,
    offset: i32,
) -> Result<Vec<work_log::BotTask>> {
    let since = window_start(range, offset.clamp(-840, 840), Utc::now())?;
    work_log::recent(
        state.pool().as_ref(),
        &since,
        agent_id,
        state.runtime.redactor(),
    )
    .await
}
