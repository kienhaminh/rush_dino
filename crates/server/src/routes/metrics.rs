use std::collections::BTreeMap;

use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{DateTime, Duration, FixedOffset, NaiveTime, SecondsFormat, TimeZone, Timelike, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::{state::AppState, usage_pricing::compute_usage_costs};

const TOP_TOOLS: usize = 10;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsQuery {
    pub range: Option<String>,
    pub tz_offset_minutes: Option<i32>,
    pub tool_name: Option<String>,
}

#[derive(Debug, Default, Serialize)]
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
    pub workflows: i64,
    pub cron_runs: i64,
    pub log_errors: i64,
}

#[derive(Debug, Default, Serialize)]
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

#[derive(Debug, Serialize)]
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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolMetrics {
    pub name: String,
    pub calls: i64,
    pub errors: i64,
    pub avg_duration_ms: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct LabelCount {
    pub label: String,
    pub count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsResponse {
    pub range: String,
    pub bucket_unit: String,
    pub since: String,
    pub totals: MetricsTotals,
    pub timeline: Vec<MetricsBucket>,
    pub models: Vec<ModelMetrics>,
    pub tools: Vec<ToolMetrics>,
    pub tool_activity: super::metrics_tool_activity::ToolActivityMetrics,
    pub tool_optimization: super::metrics_tool_optimization::ToolOptimizationMetrics,
    pub tool_quality: super::metrics_tool_quality::ToolQualityMetrics,
    pub services: Vec<super::metrics_services::ServiceMetrics>,
    pub subscriptions: Vec<super::metrics_subscriptions::SubscriptionMetrics>,
    pub run_states: Vec<LabelCount>,
    pub run_kinds: Vec<LabelCount>,
    pub workflow_states: Vec<LabelCount>,
    pub cron_statuses: Vec<LabelCount>,
    pub log_levels: Vec<LabelCount>,
    pub cache: super::metrics_cache::CacheMetrics,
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

struct Window {
    since: String,
    format: &'static str,
    modifier: String,
    keys: Vec<String>,
}

impl Window {
    fn new(range: &str, offset_minutes: i32, now: DateTime<Utc>) -> Result<(Self, &'static str)> {
        let offset = FixedOffset::east_opt(offset_minutes * 60)
            .ok_or_else(|| AppError::Validation("invalid tzOffsetMinutes".into()))?;
        let local = now.with_timezone(&offset);
        let (unit, format, step, count) = match range {
            "24h" => ("hour", "%Y-%m-%dT%H:00", Duration::hours(1), 24),
            "7d" => ("day", "%Y-%m-%d", Duration::days(1), 7),
            "30d" => ("day", "%Y-%m-%d", Duration::days(1), 30),
            other => {
                return Err(AppError::Validation(format!(
                    "range must be 24h, 7d or 30d, got {other}"
                )));
            }
        };
        let current = if unit == "hour" {
            local
                .with_minute(0)
                .and_then(|t| t.with_second(0))
                .and_then(|t| t.with_nanosecond(0))
        } else {
            offset
                .from_local_datetime(&local.date_naive().and_time(NaiveTime::MIN))
                .single()
        }
        .ok_or_else(|| AppError::Validation("cannot floor time window".into()))?;
        let first = current - step * (count - 1);
        let keys = (0..count)
            .map(|i| (first + step * i).format(format).to_string())
            .collect();
        Ok((
            Self {
                since: first
                    .with_timezone(&Utc)
                    .to_rfc3339_opts(SecondsFormat::Secs, false),
                format,
                modifier: format!("{offset_minutes} minutes"),
                keys,
            },
            unit,
        ))
    }
}

pub(super) fn window_start(range: &str, offset_minutes: i32, now: DateTime<Utc>) -> Result<String> {
    Window::new(range, offset_minutes, now).map(|(window, _)| window.since)
}

pub async fn get_metrics(
    State(state): State<AppState>,
    Query(query): Query<MetricsQuery>,
) -> Result<Json<MetricsResponse>> {
    let range = query.range.unwrap_or_else(|| "7d".to_owned());
    let offset = query
        .tz_offset_minutes
        .unwrap_or(0)
        .clamp(-14 * 60, 14 * 60);
    let now = Utc::now();
    let until = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let (window, unit) = Window::new(&range, offset, now)?;
    let pool = state.pool();
    let pool = pool.as_ref();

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

    let models = collect_usage(pool, &window, &mut buckets, &mut totals).await?;
    let services = super::metrics_services::collect(
        pool,
        &window.since,
        window.format,
        &window.modifier,
        &mut buckets,
        &mut totals,
    )
    .await?;
    collect_runs(pool, &window, &mut buckets, &mut totals).await?;
    collect_tool_timeline(pool, &window, &mut buckets, &mut totals).await?;

    totals.conversations = count(pool, "conversations", "created_at", &window).await?;
    totals.messages = count(pool, "messages", "created_at", &window).await?;

    let run_states = group(pool, "runtime_runs", "state", "created_at", &window).await?;
    let run_kinds = group(pool, "runtime_runs", "kind", "created_at", &window).await?;
    let workflow_states = group(pool, "works", "state", "created_at", &window).await?;
    let cron_statuses = group(pool, "cron_job_runs", "status", "started_at", &window).await?;
    let log_levels = group(pool, "runtime_logs", "level", "created_at", &window).await?;
    totals.workflows = workflow_states.iter().map(|item| item.count).sum();
    totals.cron_runs = cron_statuses.iter().map(|item| item.count).sum();
    totals.log_errors = log_levels
        .iter()
        .filter(|item| item.label.eq_ignore_ascii_case("error"))
        .map(|item| item.count)
        .sum();

    let tools = top_tools(pool, &window).await?;
    let tool_activity = super::metrics_tool_activity::collect(
        pool,
        &window.since,
        window.format,
        &window.modifier,
        &window.keys,
        &until,
        query.tool_name.as_deref(),
    )
    .await?;
    let tool_optimization = super::metrics_tool_optimization::collect(
        pool,
        &window.since,
        &until,
        window.format,
        &window.modifier,
    )
    .await?;
    let cache = super::metrics_cache::collect(pool, &window.since).await?;

    let timeline = buckets
        .into_values()
        .map(|mut bucket| {
            bucket.avg_ttft_ms = bucket.latency.ttft();
            bucket.avg_latency_ms = bucket.latency.total();
            bucket
        })
        .collect();

    Ok(Json(MetricsResponse {
        range,
        bucket_unit: unit.to_owned(),
        since: window.since.clone(),
        totals,
        timeline,
        models,
        tools,
        tool_activity,
        tool_optimization,
        tool_quality: super::metrics_tool_quality::collect(pool, &window.since).await?,
        services,
        subscriptions: super::metrics_subscriptions::collect(&state).await?,
        run_states,
        run_kinds,
        workflow_states,
        cron_statuses,
        log_levels,
        cache,
    }))
}

async fn collect_usage(
    pool: &SqlitePool,
    window: &Window,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) -> Result<Vec<ModelMetrics>> {
    let rows = sqlx::query(
        "SELECT strftime(?1, created_at, ?2) AS bucket, provider, model, \
                COALESCE(auth_method, '') = 'oauth' AS oauth, COUNT(*) AS calls, \
                SUM(prompt_tokens) AS prompt, SUM(completion_tokens) AS completion, \
                COALESCE(SUM(cache_read_tokens), 0) AS cache_read, \
                COALESCE(SUM(ttft_ms), 0) AS ttft_sum, COUNT(ttft_ms) AS ttft_count, \
                COALESCE(SUM(total_ms), 0) AS total_sum, COUNT(total_ms) AS total_count \
         FROM usage_metrics \
         WHERE julianday(created_at) >= julianday(?3) \
         GROUP BY bucket, provider, model, oauth",
    )
    .bind(window.format)
    .bind(&window.modifier)
    .bind(&window.since)
    .fetch_all(pool)
    .await?;

    let mut models: BTreeMap<(String, String), ModelMetrics> = BTreeMap::new();
    let mut overall = Averages::default();
    for row in rows {
        let key: String = row.get("bucket");
        let provider: String = row.get("provider");
        let model: String = row.get("model");
        let oauth: bool = row.get("oauth");
        let calls: i64 = row.get("calls");
        let prompt: i64 = row.get("prompt");
        let completion: i64 = row.get("completion");
        let cache_read: i64 = row.get("cache_read");
        let latency = Averages {
            ttft_sum: row.get("ttft_sum"),
            ttft_count: row.get("ttft_count"),
            total_sum: row.get("total_sum"),
            total_count: row.get("total_count"),
        };
        let cost = if oauth {
            0.0
        } else {
            let (input, output) = compute_usage_costs(&provider, &model, prompt, completion);
            input + output
        };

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
    Ok(models)
}

async fn collect_runs(
    pool: &SqlitePool,
    window: &Window,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT strftime(?1, created_at, ?2) AS bucket, COUNT(*) AS runs, \
                SUM(state = 'failed') AS failed \
         FROM runtime_runs \
         WHERE julianday(created_at) >= julianday(?3) \
         GROUP BY bucket",
    )
    .bind(window.format)
    .bind(&window.modifier)
    .bind(&window.since)
    .fetch_all(pool)
    .await?;
    for row in rows {
        let key: String = row.get("bucket");
        let runs: i64 = row.get("runs");
        let failed: i64 = row.get("failed");
        totals.runs += runs;
        totals.failed_runs += failed;
        if let Some(bucket) = buckets.get_mut(&key) {
            bucket.runs += runs;
            bucket.failed_runs += failed;
        }
    }
    Ok(())
}

async fn collect_tool_timeline(
    pool: &SqlitePool,
    window: &Window,
    buckets: &mut BTreeMap<String, MetricsBucket>,
    totals: &mut MetricsTotals,
) -> Result<()> {
    let rows = sqlx::query(
        "SELECT strftime(?1, created_at, ?2) AS bucket, COUNT(*) AS calls, \
                SUM(is_error = 1 OR success = 0) AS errors \
         FROM tool_metrics_effective \
         WHERE julianday(created_at) >= julianday(?3) \
         GROUP BY bucket",
    )
    .bind(window.format)
    .bind(&window.modifier)
    .bind(&window.since)
    .fetch_all(pool)
    .await?;
    for row in rows {
        let key: String = row.get("bucket");
        let calls: i64 = row.get("calls");
        let errors: i64 = row.get("errors");
        totals.tool_calls += calls;
        totals.tool_errors += errors;
        if let Some(bucket) = buckets.get_mut(&key) {
            bucket.tool_calls += calls;
            bucket.tool_errors += errors;
        }
    }
    Ok(())
}

async fn top_tools(pool: &SqlitePool, window: &Window) -> Result<Vec<ToolMetrics>> {
    let rows = sqlx::query(
        "SELECT tool_name, COUNT(*) AS calls, SUM(is_error = 1 OR success = 0) AS errors, \
                AVG(duration_ms) AS avg_duration \
         FROM tool_metrics_effective \
         WHERE julianday(created_at) >= julianday(?1) \
         GROUP BY tool_name \
         ORDER BY calls DESC, tool_name \
         LIMIT ?2",
    )
    .bind(&window.since)
    .bind(TOP_TOOLS as i64)
    .fetch_all(pool)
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

async fn count(pool: &SqlitePool, table: &str, column: &str, window: &Window) -> Result<i64> {
    let sql = format!("SELECT COUNT(*) FROM {table} WHERE julianday({column}) >= julianday(?1)");
    Ok(sqlx::query_scalar(&sql)
        .bind(&window.since)
        .fetch_one(pool)
        .await?)
}

async fn group(
    pool: &SqlitePool,
    table: &str,
    label: &str,
    column: &str,
    window: &Window,
) -> Result<Vec<LabelCount>> {
    let sql = format!(
        "SELECT {label} AS label, COUNT(*) AS count FROM {table} \
         WHERE julianday({column}) >= julianday(?1) \
         GROUP BY {label} ORDER BY count DESC, label"
    );
    let rows = sqlx::query(&sql)
        .bind(&window.since)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| LabelCount {
            label: row.get("label"),
            count: row.get("count"),
        })
        .collect())
}
