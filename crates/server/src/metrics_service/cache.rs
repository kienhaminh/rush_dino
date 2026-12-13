//! Prompt cache hit rate per Agent and per model, from `llm_call` Spans:
//! detailed Spans after the last rollup, daily aggregates up to it.
use std::collections::BTreeMap;

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqliteConnection};

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheUsage {
    pub calls: i64,
    pub prompt_tokens: i64,
    pub cache_read_tokens: i64,
    /// Cache-read share of prompt tokens; `None` without prompt tokens.
    pub hit_rate: Option<f64>,
}

impl CacheUsage {
    fn add(&mut self, calls: i64, prompt: i64, cache_read: i64) {
        self.calls += calls;
        self.prompt_tokens += prompt;
        self.cache_read_tokens += cache_read;
        self.hit_rate = (self.prompt_tokens > 0)
            .then(|| self.cache_read_tokens as f64 / self.prompt_tokens as f64);
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCacheUsage {
    /// `None` when the owner cannot be determined.
    pub bot_id: Option<String>,
    #[serde(flatten)]
    pub usage: CacheUsage,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCacheUsage {
    pub model: String,
    #[serde(flatten)]
    pub usage: CacheUsage,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheMetrics {
    #[serde(flatten)]
    pub total: CacheUsage,
    pub agents: Vec<AgentCacheUsage>,
    pub models: Vec<ModelCacheUsage>,
}

pub async fn collect(conn: &mut SqliteConnection, since: &str) -> Result<CacheMetrics> {
    let rows = sqlx::query(&format!(
        "WITH spans AS ({}), mark AS (SELECT MAX(day) AS day FROM trace_daily_aggregates) \
         SELECT agent_id, model, SUM(calls) AS calls, SUM(prompt) AS prompt, SUM(cache_read) AS cache_read FROM ( \
           SELECT s.usage_agent_id AS agent_id, COALESCE(s.model, '') AS model, 1 AS calls, \
                  COALESCE(s.prompt_tokens, 0) AS prompt, COALESCE(s.cache_read_tokens, 0) AS cache_read \
           FROM spans s, mark \
           WHERE s.kind = 'llm_call' AND s.started_at >= ?1 \
             AND (mark.day IS NULL OR substr(s.started_at, 1, 10) > mark.day) \
           UNION ALL \
           SELECT a.agent_id, a.model, a.span_count, a.prompt_tokens, a.cache_read_tokens \
           FROM trace_daily_aggregates a, mark \
           WHERE a.kind = 'llm_call' AND a.day >= substr(?1, 1, 10) AND a.day <= mark.day \
         ) GROUP BY agent_id, model",
        rushdino_agent::tracing::usage::USAGE_SPANS
    ))
    .bind(since)
    .fetch_all(&mut *conn)
    .await?;

    let mut metrics = CacheMetrics::default();
    let mut agents: BTreeMap<Option<String>, CacheUsage> = BTreeMap::new();
    let mut models: BTreeMap<String, CacheUsage> = BTreeMap::new();
    for row in rows {
        let (calls, prompt, cache_read): (i64, i64, i64) =
            (row.get("calls"), row.get("prompt"), row.get("cache_read"));
        metrics.total.add(calls, prompt, cache_read);
        // Unattributed usage remains separate from the primary bot.
        let bot_id = Some(row.get::<String, _>("agent_id")).filter(|id| !id.is_empty());
        agents
            .entry(bot_id)
            .or_default()
            .add(calls, prompt, cache_read);
        models
            .entry(row.get("model"))
            .or_default()
            .add(calls, prompt, cache_read);
    }
    metrics.agents = agents
        .into_iter()
        .map(|(bot_id, usage)| AgentCacheUsage { bot_id, usage })
        .collect();
    metrics.models = models
        .into_iter()
        .map(|(model, usage)| ModelCacheUsage { model, usage })
        .collect();
    Ok(metrics)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn recovered_main_and_unknown_usage_stay_separate() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,trace_id,created_at,updated_at)
             VALUES ('r','assistant','completed','desktop','Task','p','m','trace','now','now');
             INSERT INTO trace_spans(span_id,trace_id,kind,name,conversation_id,status,started_at,created_at)
             VALUES ('request','trace','request','request','desktop','ok','2026-11-08T10:00:00Z','now');
             INSERT INTO trace_spans(span_id,trace_id,parent_span_id,kind,name,status,model,prompt_tokens,cache_read_tokens,started_at,created_at)
             VALUES ('call','trace','request','llm_call','llm_call','ok','m',100,40,'2026-11-08T10:00:01Z','now'),
                    ('unknown','unknown',NULL,'llm_call','llm_call','ok','m',25,5,'2026-11-08T10:00:02Z','now');"
        ).execute(&pool).await.unwrap();
        let metrics = collect(&mut pool.acquire().await.unwrap(), "2026-11-01")
            .await
            .unwrap();
        let main = metrics
            .agents
            .iter()
            .find(|a| a.bot_id.as_deref() == Some(main_id.as_str()))
            .unwrap();
        let unknown = metrics.agents.iter().find(|a| a.bot_id.is_none()).unwrap();
        assert_eq!(
            (
                main.usage.calls,
                main.usage.prompt_tokens,
                main.usage.cache_read_tokens
            ),
            (1, 100, 40)
        );
        assert_eq!(
            (
                unknown.usage.calls,
                unknown.usage.prompt_tokens,
                unknown.usage.cache_read_tokens
            ),
            (1, 25, 5)
        );
    }
}
