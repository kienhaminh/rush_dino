//! SQLite store for trace spans, paginated trace queries, and aggregated usage/cache metrics.
use std::collections::BTreeMap;

use chrono::{SecondsFormat, Utc};
use rushdino_common::{Result, db};
use serde_json::Value;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use super::types::{
    BotMetrics, KindMetrics, MetricsQuery, ModelMetrics, NewSpan, SpanFinish, TraceDetail,
    TraceList, TraceMetrics, TraceQuery, TraceSpan, TraceSummary, cache_hit_rate,
};
use crate::constants::{TRACE_DEFAULT_LIMIT, TRACE_MAX_LIMIT};

/// Single-table SQLite trace & metrics store sharing the application pool.
#[derive(Clone)]
pub struct TraceStore {
    pool: SqlitePool,
}

impl TraceStore {
    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    pub(crate) async fn start_span(&self, span: NewSpan<'_>) -> Result<()> {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let attrs = span.attributes.map(|v| v.to_string());
        sqlx::query(
            "INSERT INTO trace_spans (
                span_id, trace_id, parent_span_id, bot_id, conversation_id,
                kind, name, status, provider, model, input_excerpt, attributes, started_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, 'running', ?, ?, ?, ?, ?)",
        )
        .bind(span.span_id)
        .bind(span.trace_id)
        .bind(span.parent_span_id)
        .bind(span.bot_id)
        .bind(span.conversation_id)
        .bind(span.kind)
        .bind(span.name)
        .bind(span.provider)
        .bind(span.model)
        .bind(span.input_excerpt)
        .bind(attrs)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn finish_span(&self, span_id: &str, finish: SpanFinish) -> Result<()> {
        let ended_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        sqlx::query(
            "UPDATE trace_spans
             SET status = ?, failure_class = ?,
                 prompt_tokens = ?, completion_tokens = ?,
                 cache_read_tokens = ?, cache_write_tokens = ?,
                 ttft_ms = ?, duration_ms = ?, output_excerpt = ?, ended_at = ?
             WHERE span_id = ?",
        )
        .bind(finish.status)
        .bind(finish.failure_class)
        .bind(finish.prompt_tokens.map(|v| v as i64))
        .bind(finish.completion_tokens.map(|v| v as i64))
        .bind(finish.cache_read_tokens.map(|v| v as i64))
        .bind(finish.cache_write_tokens.map(|v| v as i64))
        .bind(finish.ttft_ms)
        .bind(finish.duration_ms)
        .bind(finish.output_excerpt)
        .bind(ended_at)
        .bind(span_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn delete_trace(&self, trace_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM trace_spans WHERE trace_id = ?")
            .bind(trace_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Lists paginated root traces matching `query`, ordered newest first.
    pub async fn list_traces(&self, query: &TraceQuery) -> Result<TraceList> {
        let limit = query
            .limit
            .unwrap_or(TRACE_DEFAULT_LIMIT)
            .clamp(1, TRACE_MAX_LIMIT) as i64;
        let offset = query.offset.unwrap_or(0) as i64;

        let mut count_qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT COUNT(*) AS cnt FROM trace_spans r WHERE r.parent_span_id IS NULL",
        );
        push_root_filters(&mut count_qb, query);
        let total = count_qb
            .build()
            .fetch_one(&self.pool)
            .await?
            .get::<i64, _>("cnt") as u64;

        let mut list_qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT
                r.trace_id, r.bot_id, r.conversation_id, r.kind, r.name, r.status,
                r.failure_class, r.duration_ms, r.started_at,
                (SELECT COUNT(*) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS span_count,
                (SELECT SUM(s.prompt_tokens) FROM trace_spans s WHERE s.trace_id = r.trace_id AND s.kind = 'llm_call') AS prompt_tokens,
                (SELECT SUM(s.completion_tokens) FROM trace_spans s WHERE s.trace_id = r.trace_id AND s.kind = 'llm_call') AS completion_tokens,
                (SELECT SUM(s.cache_read_tokens) FROM trace_spans s WHERE s.trace_id = r.trace_id AND s.kind = 'llm_call') AS cache_read_tokens,
                (SELECT SUM(s.cache_write_tokens) FROM trace_spans s WHERE s.trace_id = r.trace_id AND s.kind = 'llm_call') AS cache_write_tokens
             FROM trace_spans r
             WHERE r.parent_span_id IS NULL",
        );
        push_root_filters(&mut list_qb, query);
        list_qb.push(" ORDER BY r.started_at DESC LIMIT ");
        list_qb.push_bind(limit);
        list_qb.push(" OFFSET ");
        list_qb.push_bind(offset);

        let rows = list_qb.build().fetch_all(&self.pool).await?;
        let items = rows
            .into_iter()
            .map(|r| TraceSummary {
                trace_id: r.get("trace_id"),
                bot_id: r.get("bot_id"),
                conversation_id: r.get("conversation_id"),
                kind: r.get("kind"),
                name: r.get("name"),
                status: r.get("status"),
                failure_class: r.get("failure_class"),
                duration_ms: r.get("duration_ms"),
                started_at: r.get("started_at"),
                span_count: r.get::<i64, _>("span_count").max(0) as u64,
                prompt_tokens: opt_u64(r.get::<Option<i64>, _>("prompt_tokens")),
                completion_tokens: opt_u64(r.get::<Option<i64>, _>("completion_tokens")),
                cache_read_tokens: opt_u64(r.get::<Option<i64>, _>("cache_read_tokens")),
                cache_write_tokens: opt_u64(r.get::<Option<i64>, _>("cache_write_tokens")),
            })
            .collect();

        Ok(TraceList { items, total })
    }

    /// Loads all spans belonging to `trace_id`, ordered chronologically.
    pub async fn get_trace(&self, trace_id: &str) -> Result<Option<TraceDetail>> {
        let rows = sqlx::query(
            "SELECT
                span_id, trace_id, parent_span_id, bot_id, conversation_id,
                kind, name, status, failure_class, provider, model,
                prompt_tokens, completion_tokens, cache_read_tokens, cache_write_tokens,
                ttft_ms, duration_ms, input_excerpt, output_excerpt, attributes,
                started_at, ended_at
             FROM trace_spans
             WHERE trace_id = ?
             ORDER BY started_at ASC, rowid ASC",
        )
        .bind(trace_id)
        .fetch_all(&self.pool)
        .await?;

        if rows.is_empty() {
            return Ok(None);
        }
        let spans = rows
            .into_iter()
            .map(|r| TraceSpan {
                span_id: r.get("span_id"),
                trace_id: r.get("trace_id"),
                parent_span_id: r.get("parent_span_id"),
                bot_id: r.get("bot_id"),
                conversation_id: r.get("conversation_id"),
                kind: r.get("kind"),
                name: r.get("name"),
                status: r.get("status"),
                failure_class: r.get("failure_class"),
                provider: r.get("provider"),
                model: r.get("model"),
                prompt_tokens: opt_u64(r.get::<Option<i64>, _>("prompt_tokens")),
                completion_tokens: opt_u64(r.get::<Option<i64>, _>("completion_tokens")),
                cache_read_tokens: opt_u64(r.get::<Option<i64>, _>("cache_read_tokens")),
                cache_write_tokens: opt_u64(r.get::<Option<i64>, _>("cache_write_tokens")),
                ttft_ms: r.get("ttft_ms"),
                duration_ms: r.get("duration_ms"),
                input_excerpt: r.get("input_excerpt"),
                output_excerpt: r.get("output_excerpt"),
                attributes: r
                    .get::<Option<String>, _>("attributes")
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok()),
                started_at: r.get("started_at"),
                ended_at: r.get("ended_at"),
            })
            .collect();

        Ok(Some(TraceDetail {
            trace_id: trace_id.to_owned(),
            spans,
        }))
    }

    /// Aggregates token usage, prompt-cache hit rates, latency, and breakdowns across matching spans.
    pub async fn metrics(&self, query: &MetricsQuery) -> Result<TraceMetrics> {
        let mut qb: QueryBuilder<'_, Sqlite> = QueryBuilder::new(
            "SELECT
                parent_span_id, bot_id, kind, status, provider, model,
                prompt_tokens, completion_tokens, cache_read_tokens, cache_write_tokens,
                ttft_ms, duration_ms
             FROM trace_spans
             WHERE 1 = 1",
        );
        if let Some(bot_id) = query.bot_id.as_deref().filter(|s| !s.is_empty()) {
            qb.push(" AND bot_id = ").push_bind(bot_id);
        }
        if let Some(conv) = query.conversation_id.as_deref().filter(|s| !s.is_empty()) {
            qb.push(" AND conversation_id = ").push_bind(conv);
        }
        if let Some(from) = query.from.as_deref().filter(|s| !s.is_empty()) {
            qb.push(" AND started_at >= ").push_bind(from);
        }
        let rows = qb.build().fetch_all(&self.pool).await?;

        let mut total = TotalStats::default();
        let mut bots: BTreeMap<String, BotStats> = BTreeMap::new();
        let mut models: BTreeMap<(String, String), ModelStats> = BTreeMap::new();
        let mut kinds: BTreeMap<String, KindStats> = BTreeMap::new();

        for r in rows {
            let is_root = r.get::<Option<String>, _>("parent_span_id").is_none();
            let bot_id: String = r.get("bot_id");
            let kind: String = r.get("kind");
            let status: String = r.get("status");
            let is_err = status == "error";
            let duration_ms: Option<i64> = r.get("duration_ms");
            let ttft_ms: Option<i64> = r.get("ttft_ms");
            let bot = bots.entry(bot_id).or_default();

            if is_root {
                total.traces += 1;
                bot.traces += 1;
                let k = kinds.entry(kind.clone()).or_default();
                k.traces += 1;
                if is_err {
                    total.failed_traces += 1;
                    bot.failed_traces += 1;
                    k.failed_traces += 1;
                }
                if let Some(d) = duration_ms {
                    k.duration_sum += d as f64;
                    k.duration_count += 1;
                }
                continue;
            }

            if kind == "tool_call" {
                total.tool_calls += 1;
                bot.tool_calls += 1;
                if is_err {
                    total.tool_errors += 1;
                    bot.tool_errors += 1;
                }
                continue;
            }

            if kind == "llm_call" {
                let prompt = opt_u64(r.get::<Option<i64>, _>("prompt_tokens")).unwrap_or(0);
                let completion = opt_u64(r.get::<Option<i64>, _>("completion_tokens")).unwrap_or(0);
                let cache_read_opt = opt_u64(r.get::<Option<i64>, _>("cache_read_tokens"));
                let cache_write =
                    opt_u64(r.get::<Option<i64>, _>("cache_write_tokens")).unwrap_or(0);
                let cache_read = cache_read_opt.unwrap_or(0);
                let has_cache = cache_read_opt.is_some();

                total.llm_calls += 1;
                total.prompt_tokens += prompt;
                total.completion_tokens += completion;
                total.cache_read_tokens += cache_read;
                total.cache_write_tokens += cache_write;
                total.has_cache |= has_cache;
                if let Some(d) = duration_ms {
                    total.duration_sum += d as f64;
                    total.duration_count += 1;
                }
                if let Some(t) = ttft_ms {
                    total.ttft_sum += t as f64;
                    total.ttft_count += 1;
                }

                bot.llm_calls += 1;
                bot.prompt_tokens += prompt;
                bot.completion_tokens += completion;
                bot.cache_read_tokens += cache_read;
                bot.cache_write_tokens += cache_write;
                bot.has_cache |= has_cache;

                let provider = r
                    .get::<Option<String>, _>("provider")
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "unknown".to_owned());
                let model = r
                    .get::<Option<String>, _>("model")
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "unknown".to_owned());
                let m = models.entry((provider, model)).or_default();
                m.llm_calls += 1;
                m.prompt_tokens += prompt;
                m.completion_tokens += completion;
                m.cache_read_tokens += cache_read;
                m.cache_write_tokens += cache_write;
                m.has_cache |= has_cache;
                if let Some(d) = duration_ms {
                    m.duration_sum += d as f64;
                    m.duration_count += 1;
                }
                if let Some(t) = ttft_ms {
                    m.ttft_sum += t as f64;
                    m.ttft_count += 1;
                }
            }
        }

        let by_bot = bots
            .into_iter()
            .map(|(bot_id, b)| BotMetrics {
                bot_id,
                traces: b.traces,
                failed_traces: b.failed_traces,
                llm_calls: b.llm_calls,
                tool_calls: b.tool_calls,
                tool_errors: b.tool_errors,
                prompt_tokens: b.prompt_tokens,
                completion_tokens: b.completion_tokens,
                cache_read_tokens: b.cache_read_tokens,
                cache_write_tokens: b.cache_write_tokens,
                cache_hit_rate: cache_hit_rate(b.prompt_tokens, b.cache_read_tokens, b.has_cache),
            })
            .collect();

        let by_model = models
            .into_iter()
            .map(|((provider, model), m)| ModelMetrics {
                provider,
                model,
                llm_calls: m.llm_calls,
                prompt_tokens: m.prompt_tokens,
                completion_tokens: m.completion_tokens,
                cache_read_tokens: m.cache_read_tokens,
                cache_write_tokens: m.cache_write_tokens,
                cache_hit_rate: cache_hit_rate(m.prompt_tokens, m.cache_read_tokens, m.has_cache),
                avg_duration_ms: avg(m.duration_sum, m.duration_count),
                avg_ttft_ms: avg(m.ttft_sum, m.ttft_count),
            })
            .collect();

        let by_kind = kinds
            .into_iter()
            .map(|(kind, k)| KindMetrics {
                kind,
                traces: k.traces,
                failed_traces: k.failed_traces,
                avg_duration_ms: avg(k.duration_sum, k.duration_count),
            })
            .collect();

        Ok(TraceMetrics {
            traces: total.traces,
            failed_traces: total.failed_traces,
            llm_calls: total.llm_calls,
            tool_calls: total.tool_calls,
            tool_errors: total.tool_errors,
            prompt_tokens: total.prompt_tokens,
            completion_tokens: total.completion_tokens,
            cache_read_tokens: total.cache_read_tokens,
            cache_write_tokens: total.cache_write_tokens,
            cache_hit_rate: cache_hit_rate(
                total.prompt_tokens,
                total.cache_read_tokens,
                total.has_cache,
            ),
            avg_duration_ms: avg(total.duration_sum, total.duration_count),
            avg_ttft_ms: avg(total.ttft_sum, total.ttft_count),
            by_bot,
            by_model,
            by_kind,
        })
    }
}

fn push_root_filters<'a>(qb: &mut QueryBuilder<'a, Sqlite>, query: &'a TraceQuery) {
    if let Some(bot_id) = query.bot_id.as_deref().filter(|s| !s.is_empty()) {
        qb.push(" AND r.bot_id = ").push_bind(bot_id);
    }
    if let Some(conv) = query.conversation_id.as_deref().filter(|s| !s.is_empty()) {
        qb.push(" AND r.conversation_id = ").push_bind(conv);
    }
    if let Some(kind) = query.kind.as_deref().filter(|s| !s.is_empty()) {
        qb.push(" AND r.kind = ").push_bind(kind);
    }
    if let Some(status) = query.status.as_deref().filter(|s| !s.is_empty()) {
        qb.push(" AND r.status = ").push_bind(status);
    }
    if let Some(from) = query.from.as_deref().filter(|s| !s.is_empty()) {
        qb.push(" AND r.started_at >= ").push_bind(from);
    }
}

fn opt_u64(v: Option<i64>) -> Option<u64> {
    v.map(|n| n.max(0) as u64)
}

fn avg(sum: f64, count: u64) -> Option<f64> {
    (count > 0).then(|| sum / count as f64)
}

#[derive(Default)]
struct TotalStats {
    traces: u64,
    failed_traces: u64,
    llm_calls: u64,
    tool_calls: u64,
    tool_errors: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    has_cache: bool,
    duration_sum: f64,
    duration_count: u64,
    ttft_sum: f64,
    ttft_count: u64,
}

#[derive(Default)]
struct BotStats {
    traces: u64,
    failed_traces: u64,
    llm_calls: u64,
    tool_calls: u64,
    tool_errors: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    has_cache: bool,
}

#[derive(Default)]
struct ModelStats {
    llm_calls: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    has_cache: bool,
    duration_sum: f64,
    duration_count: u64,
    ttft_sum: f64,
    ttft_count: u64,
}

#[derive(Default)]
struct KindStats {
    traces: u64,
    failed_traces: u64,
    duration_sum: f64,
    duration_count: u64,
}
