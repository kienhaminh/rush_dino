use axum::{
    extract::{Query, State},
    Json,
};
use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::state::AppState;

const MEASURED: &str = "WITH measured AS (
    SELECT span_id, conversation_id, provider, model, prompt_tokens, cache_read_tokens, started_at
    FROM trace_spans
    WHERE kind = 'llm_call' AND prompt_tokens >= 0
      AND julianday(started_at) >= julianday(?1)
      AND CASE WHEN json_valid(attributes_json)
          THEN json_extract(attributes_json, '$.breakdownScaled') ELSE 0 END = 1
)";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptCacheQuery {
    range: Option<String>,
    tz_offset_minutes: Option<i32>,
    conversation_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptCacheReport {
    range: String,
    since: String,
    conversations: Vec<Conversation>,
    selected_conversation_id: Option<String>,
    points: Vec<Point>,
    summary: Summary,
    truncated: bool,
}

#[derive(Debug, Serialize)]
struct Conversation {
    id: String,
    title: String,
    calls: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Point {
    id: String,
    call_index: i64,
    created_at: String,
    provider: String,
    model: String,
    prompt_tokens: i64,
    cache_read_tokens: Option<i64>,
    uncached_tokens: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    calls: i64,
    reported_calls: i64,
    prompt_tokens: i64,
    reported_prompt_tokens: i64,
    cache_read_tokens: i64,
    hit_rate: Option<f64>,
}

pub async fn get_prompt_cache(
    State(state): State<AppState>,
    Query(query): Query<PromptCacheQuery>,
) -> Result<Json<PromptCacheReport>> {
    let range = query.range.unwrap_or_else(|| "7d".into());
    let offset = query.tz_offset_minutes.unwrap_or(0).clamp(-840, 840);
    let since = super::metrics::window_start(&range, offset, Utc::now())?;
    let pool = state.pool();
    let mut transaction = pool.begin().await?;
    let rows = sqlx::query(&format!(
        "{MEASURED}
        SELECT c.id, c.title, COUNT(*) AS calls
        FROM measured m JOIN conversations c ON c.id = m.conversation_id
        GROUP BY c.id ORDER BY MAX(julianday(m.started_at)) DESC, c.id"
    ))
    .bind(&since)
    .fetch_all(&mut *transaction)
    .await?;
    let mut conversations: Vec<Conversation> = rows
        .into_iter()
        .map(|row| Conversation {
            id: row.get("id"),
            title: row.get("title"),
            calls: row.get("calls"),
        })
        .collect();
    let selected = query
        .conversation_id
        .or_else(|| conversations.first().map(|c| c.id.clone()));
    if let Some(id) = &selected {
        if !conversations.iter().any(|c| c.id == *id) {
            let row = sqlx::query("SELECT id, title FROM conversations WHERE id = ?1")
                .bind(id)
                .fetch_optional(&mut *transaction)
                .await?
                .ok_or_else(|| AppError::NotFound(format!("conversation {id}")))?;
            conversations.push(Conversation {
                id: row.get("id"),
                title: row.get("title"),
                calls: 0,
            });
        }
    }
    let mut summary = Summary::default();
    let mut points = Vec::new();
    if let Some(id) = &selected {
        let row = sqlx::query(&format!("{MEASURED}
            SELECT COUNT(*) AS calls, COALESCE(SUM(prompt_tokens), 0) AS prompt,
                COUNT(CASE WHEN cache_read_tokens BETWEEN 0 AND prompt_tokens THEN 1 END) AS reported,
                COALESCE(SUM(CASE WHEN cache_read_tokens BETWEEN 0 AND prompt_tokens
                    THEN prompt_tokens ELSE 0 END), 0) AS reported_prompt,
                COALESCE(SUM(CASE WHEN cache_read_tokens BETWEEN 0 AND prompt_tokens
                    THEN cache_read_tokens ELSE 0 END), 0) AS cache_read
            FROM measured WHERE conversation_id = ?2"))
            .bind(&since).bind(id).fetch_one(&mut *transaction).await?;
        summary.calls = row.get("calls");
        summary.prompt_tokens = row.get("prompt");
        summary.reported_calls = row.get("reported");
        summary.reported_prompt_tokens = row.get("reported_prompt");
        summary.cache_read_tokens = row.get("cache_read");
        summary.hit_rate = (summary.reported_prompt_tokens > 0)
            .then(|| summary.cache_read_tokens as f64 / summary.reported_prompt_tokens as f64);
        let rows = sqlx::query(&format!(
            "{MEASURED}, ordered AS (
            SELECT *, ROW_NUMBER() OVER (ORDER BY julianday(started_at), span_id) AS call_index
            FROM measured WHERE conversation_id = ?2
        ) SELECT * FROM ordered ORDER BY call_index DESC LIMIT 500"
        ))
        .bind(&since)
        .bind(id)
        .fetch_all(&mut *transaction)
        .await?;
        points = rows
            .into_iter()
            .rev()
            .map(|row| {
                let prompt: i64 = row.get("prompt_tokens");
                let cache: Option<i64> = row.get("cache_read_tokens");
                let cache = cache.filter(|read| (0..=prompt).contains(read));
                Point {
                    id: row.get("span_id"),
                    call_index: row.get("call_index"),
                    created_at: row.get("started_at"),
                    provider: row.get::<Option<String>, _>("provider").unwrap_or_default(),
                    model: row.get::<Option<String>, _>("model").unwrap_or_default(),
                    prompt_tokens: prompt,
                    cache_read_tokens: cache,
                    uncached_tokens: cache.map(|read| prompt - read),
                }
            })
            .collect();
    }
    transaction.commit().await?;
    let truncated = summary.calls > points.len() as i64;
    Ok(Json(PromptCacheReport {
        range,
        since,
        conversations,
        selected_conversation_id: selected,
        points,
        summary,
        truncated,
    }))
}
