#[path = "metrics_data.rs"]
mod data;
#[path = "metrics_usage.rs"]
mod usage;

use std::collections::BTreeMap;

use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{DateTime, Duration, FixedOffset, NaiveTime, TimeZone, Timelike, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

use crate::state::AppState;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsQuery {
    range: Option<String>,
    tz_offset_minutes: Option<i32>,
    conversation_id: Option<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Totals {
    pub received_messages: i64,
    pub replies: i64,
    pub active_conversations: i64,
    pub active_participants: i64,
    pub direct_replies: i64,
    pub proactive_replies: i64,
    pub silent_turns: i64,
    pub cooldown_skips: i64,
    pub mentions_only_skips: i64,
    pub failed_runs: i64,
    pub pending_replies: i64,
    pub retrying_replies: i64,
    pub cancelled_replies: i64,
    pub unconfirmed_replies: i64,
    pub running_runs: i64,
    pub awaiting_approval: i64,
    pub awaiting_input: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cache_read_tokens: i64,
    pub llm_calls: i64,
    pub estimated_cost_usd: Option<f64>,
    pub unpriced_calls: i64,
    pub subscription_calls: i64,
    pub avg_response_ms: Option<f64>,
    pub p95_response_ms: Option<f64>,
    pub avg_queue_ms: Option<f64>,
    pub avg_processing_ms: Option<f64>,
    pub avg_delivery_ms: Option<f64>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Bucket {
    pub bucket: String,
    pub received_messages: i64,
    pub replies: i64,
    pub total_tokens: i64,
    pub estimated_cost_usd: Option<f64>,
    pub unpriced_calls: i64,
    pub subscription_calls: i64,
    #[serde(skip)]
    pub priced_calls: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Conversation {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub last_received_at: Option<String>,
    pub last_sent_at: Option<String>,
    pub last_error: Option<String>,
    pub totals: Totals,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Model {
    pub provider: String,
    pub model: String,
    pub calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cache_read_tokens: i64,
    pub estimated_cost_usd: Option<f64>,
    pub unpriced_calls: i64,
    pub subscription_calls: i64,
    #[serde(skip)]
    pub priced_calls: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    state: String,
    bot_username: Option<String>,
    last_received_at: Option<String>,
    last_sent_at: Option<String>,
    disconnects: i64,
    last_error: Option<String>,
    first_connected_at: Option<String>,
    last_connected_at: Option<String>,
    history: Vec<ConnectionEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionEvent {
    state: String,
    bot_username: Option<String>,
    message: Option<String>,
    created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsResponse {
    range: String,
    bucket_unit: &'static str,
    since: String,
    generated_at: String,
    connection: Connection,
    totals: Totals,
    timeline: Vec<Bucket>,
    conversations: Vec<Conversation>,
    models: Vec<Model>,
}

pub(super) struct Window {
    pub since: DateTime<Utc>,
    pub now: DateTime<Utc>,
    offset: FixedOffset,
    unit: &'static str,
    format: &'static str,
    keys: Vec<String>,
}

impl Window {
    fn new(range: &str, offset_minutes: i32) -> Result<Self> {
        let offset = offset_minutes
            .checked_mul(60)
            .and_then(FixedOffset::east_opt)
            .ok_or_else(|| AppError::Validation("invalid tzOffsetMinutes".into()))?;
        let now = Utc::now();
        let local = now.with_timezone(&offset);
        let (unit, format, step, count) = match range {
            "24h" => ("hour", "%Y-%m-%dT%H:00", Duration::hours(1), 24),
            "7d" => ("day", "%Y-%m-%d", Duration::days(1), 7),
            "30d" => ("day", "%Y-%m-%d", Duration::days(1), 30),
            _ => return Err(AppError::Validation("range must be 24h, 7d or 30d".into())),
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
        .ok_or_else(|| AppError::Validation("invalid time window".into()))?;
        let first = current - step * (count - 1);
        let keys = (0..count)
            .map(|i| (first + step * i).format(format).to_string())
            .collect();
        Ok(Self {
            since: first.with_timezone(&Utc),
            now,
            offset,
            unit,
            format,
            keys,
        })
    }

    pub fn contains(&self, time: &str) -> bool {
        parse_time(time).is_some_and(|time| time >= self.since && time <= self.now)
    }

    pub fn bucket<'a>(
        &self,
        buckets: &'a mut BTreeMap<String, Bucket>,
        time: &str,
    ) -> Option<&'a mut Bucket> {
        let time = parse_time(time)?;
        buckets.get_mut(
            &time
                .with_timezone(&self.offset)
                .format(self.format)
                .to_string(),
        )
    }
}

pub(super) fn parse_time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

pub async fn get_metrics(
    State(state): State<AppState>,
    Query(query): Query<MetricsQuery>,
) -> Result<Json<MetricsResponse>> {
    let range = query.range.as_deref().unwrap_or("24h");
    let window = Window::new(range, query.tz_offset_minutes.unwrap_or(0))?;
    let pool = state.pool();
    let mut transaction = pool.begin().await?;
    let mut conversations =
        data::conversations(&mut transaction, query.conversation_id.as_deref()).await?;
    let mut totals = data::Accumulator::default();
    let mut timeline: BTreeMap<_, _> = window
        .keys
        .iter()
        .map(|key| {
            (
                key.clone(),
                Bucket {
                    bucket: key.clone(),
                    estimated_cost_usd: Some(0.0),
                    ..Default::default()
                },
            )
        })
        .collect();
    data::updates(
        &mut transaction,
        &window,
        &mut conversations,
        &mut totals,
        &mut timeline,
    )
    .await?;
    data::replies(
        &mut transaction,
        &window,
        &mut conversations,
        &mut totals,
        &mut timeline,
    )
    .await?;
    let models = usage::collect(
        &mut transaction,
        &window,
        &mut conversations,
        &mut totals,
        &mut timeline,
    )
    .await?;
    let disconnects = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM (SELECT state,created_at,LAG(state) OVER (ORDER BY id) AS previous \
         FROM telegram_connection_events) WHERE state='error' AND previous='connected' \
         AND julianday(created_at)>=julianday(?) AND julianday(created_at)<=julianday(?)",
    )
    .bind(window.since.to_rfc3339())
    .bind(window.now.to_rfc3339())
    .fetch_one(&mut *transaction)
    .await?;
    let (first_connected_at, last_connected_at) =
        sqlx::query_as::<_, (Option<String>, Option<String>)>(
            "SELECT \
         (SELECT created_at FROM telegram_connection_events WHERE state='connected' \
          ORDER BY julianday(created_at),id LIMIT 1), \
         (SELECT created_at FROM telegram_connection_events WHERE state='connected' \
          ORDER BY julianday(created_at) DESC,id DESC LIMIT 1)",
        )
        .fetch_one(&mut *transaction)
        .await?;
    let history = sqlx::query_as::<_, (String, Option<String>, Option<String>, String)>(
        "SELECT e.state,b.username,e.error_category,e.created_at \
         FROM telegram_connection_events e LEFT JOIN telegram_bot_state b ON b.bot_id=e.bot_id \
         ORDER BY julianday(e.created_at) DESC,e.id DESC LIMIT 100",
    )
    .fetch_all(&mut *transaction)
    .await?
    .into_iter()
    .map(
        |(state, bot_username, category, created_at)| ConnectionEvent {
            state,
            bot_username,
            message: category.map(|category| super::status_error(&category).to_owned()),
            created_at,
        },
    )
    .collect();
    transaction.commit().await?;
    let status = super::status(State(state)).await?.0;
    let last_received_at = conversations
        .values()
        .filter_map(|c| c.row.last_received_at.clone())
        .max_by_key(|t| parse_time(t));
    let last_sent_at = conversations
        .values()
        .filter_map(|c| c.row.last_sent_at.clone())
        .max_by_key(|t| parse_time(t));
    totals.totals.active_conversations = conversations
        .values()
        .filter(|c| {
            c.metrics.totals.received_messages > 0
                || c.metrics.totals.replies > 0
                || c.metrics.totals.llm_calls > 0
        })
        .count() as i64;
    let mut rows: Vec<_> = conversations
        .into_values()
        .map(|mut c| {
            c.row.totals = c.metrics.finish();
            c.row
        })
        .collect();
    rows.sort_by(|a, b| {
        parse_time(b.last_received_at.as_deref().unwrap_or(""))
            .cmp(&parse_time(a.last_received_at.as_deref().unwrap_or("")))
            .then(a.id.cmp(&b.id))
    });
    Ok(Json(MetricsResponse {
        range: range.to_owned(),
        bucket_unit: window.unit,
        since: window.since.to_rfc3339(),
        generated_at: window.now.to_rfc3339(),
        connection: Connection {
            state: status.state,
            bot_username: status.bot_username,
            last_received_at,
            last_sent_at,
            disconnects,
            last_error: status.last_error,
            first_connected_at,
            last_connected_at,
            history,
        },
        totals: totals.finish(),
        timeline: timeline.into_values().collect(),
        conversations: rows,
        models,
    }))
}
