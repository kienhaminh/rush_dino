//! Read-only API for inspecting persisted inter-agent messages.

use axum::{extract::Path, extract::Query, extract::State, Json};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rushdino_agent::{AgentMessage, AgentMessageState, AgentMessageStore};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

use crate::state::AppState;

const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 100;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamActivityQuery {
    limit: Option<u32>,
    before: Option<String>,
    agent: Option<String>,
    state: Option<String>,
    since: Option<String>,
    until: Option<String>,
    date: Option<String>,
    tz_offset_mins: Option<i64>,
    kind: Option<String>,
    mission_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamActivityCursor {
    created_at: String,
    id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamActivityPage {
    items: Vec<AgentMessage>,
    next_cursor: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamActivityDetail {
    message: AgentMessage,
    replies: Vec<AgentMessage>,
    replies_truncated: bool,
}

fn invalid_query(message: &str) -> AppError {
    AppError::Validation(message.to_owned())
}

fn parse_state(value: Option<&str>) -> Result<Option<AgentMessageState>> {
    match value {
        None => Ok(None),
        Some("pending") => Ok(Some(AgentMessageState::Pending)),
        Some("processing") => Ok(Some(AgentMessageState::Processing)),
        Some("processed") => Ok(Some(AgentMessageState::Processed)),
        Some("failed") => Ok(Some(AgentMessageState::Failed)),
        Some(_) => Err(invalid_query(
            "state must be pending, processing, processed, or failed",
        )),
    }
}

fn parse_time(value: Option<&str>, label: &str) -> Result<Option<String>> {
    value
        .map(|value| {
            chrono::DateTime::parse_from_rfc3339(value)
                .map(|at| {
                    at.with_timezone(&chrono::Utc)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                })
                .map_err(|_| invalid_query(&format!("{label} must be an RFC 3339 time")))
        })
        .transpose()
}

fn parse_date_bounds(
    date: Option<&str>,
    tz_offset_mins: Option<i64>,
) -> Result<Option<(String, String)>> {
    let Some(raw) = date.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let naive = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .map_err(|_| invalid_query("date must be formatted as YYYY-MM-DD"))?;
    let start_naive = naive
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| invalid_query("invalid date"))?;
    let offset = tz_offset_mins
        .unwrap_or(0)
        .clamp(-840, 840);
    // JS getTimezoneOffset() returns minutes behind UTC (e.g. Tokyo UTC+9 is -540).
    let start_utc = start_naive.and_utc() + chrono::Duration::minutes(offset);
    let end_utc = start_utc + chrono::Duration::days(1);
    Ok(Some((
        start_utc.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        end_utc.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    )))
}

fn decode_cursor(value: &str) -> Result<TeamActivityCursor> {
    if value.is_empty() || value.len() > 1024 {
        return Err(invalid_query("before cursor is malformed"));
    }
    let cursor: TeamActivityCursor = URL_SAFE_NO_PAD
        .decode(value)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| invalid_query("before cursor is malformed"))?;
    if cursor.created_at.trim().is_empty()
        || cursor.id.trim().is_empty()
        || cursor.created_at.len() > 256
        || cursor.id.len() > 256
        || chrono::DateTime::parse_from_rfc3339(&cursor.created_at).is_err()
    {
        return Err(invalid_query("before cursor is malformed"));
    }
    Ok(cursor)
}

fn encode_cursor(message: &AgentMessage) -> String {
    let cursor = TeamActivityCursor {
        created_at: message.created_at.clone(),
        id: message.id.clone(),
    };
    URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&cursor).expect("team activity cursor is JSON serializable"))
}

/// GET /api/team-activity?limit=50&before=<cursor>&agent=<id>&state=<state>&since=<rfc3339>
pub(crate) async fn list_team_activity(
    State(state): State<AppState>,
    Query(query): Query<TeamActivityQuery>,
) -> Result<Json<TeamActivityPage>> {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(invalid_query("limit must be between 1 and 100"));
    }
    if query
        .agent
        .as_deref()
        .is_some_and(|agent| agent.trim().is_empty())
    {
        return Err(invalid_query("agent must not be empty"));
    }
    let state_filter = parse_state(query.state.as_deref())?;
    let date_bounds = parse_date_bounds(query.date.as_deref(), query.tz_offset_mins)?;
    let explicit_since = parse_time(query.since.as_deref(), "since")?;
    let explicit_until = parse_time(query.until.as_deref(), "until")?;
    let (since, until) = match date_bounds {
        Some((day_start, day_end)) => (Some(day_start), Some(day_end)),
        None => (explicit_since, explicit_until),
    };
    let kind_filter = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mission_filter = query
        .mission_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cursor = query.before.as_deref().map(decode_cursor).transpose()?;
    let before = cursor
        .as_ref()
        .map(|cursor| (cursor.created_at.as_str(), cursor.id.as_str()));
    let mut items = match state.engine_opt() {
        Some(engine) => {
            engine
                .list_team_activity_messages_filtered(
                    i64::from(limit) + 1,
                    before,
                    query.agent.as_deref(),
                    state_filter,
                    since.as_deref(),
                    until.as_deref(),
                    kind_filter,
                    mission_filter,
                )
                .await?
        }
        None => {
            AgentMessageStore::new(state.pool())
                .list_page_filtered(
                    i64::from(limit) + 1,
                    before,
                    query.agent.as_deref(),
                    state_filter,
                    since.as_deref(),
                    until.as_deref(),
                    kind_filter,
                    mission_filter,
                )
                .await?
        }
    };

    let has_more = items.len() > limit as usize;
    if has_more {
        items.truncate(limit as usize);
    }
    let next_cursor = has_more.then(|| encode_cursor(items.last().expect("non-empty page")));

    Ok(Json(TeamActivityPage { items, next_cursor }))
}

/// GET /api/team-activity/:id. At most the 100 oldest direct replies are returned;
/// `repliesTruncated` indicates when additional direct replies exist.
pub(crate) async fn get_team_activity_message(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<TeamActivityDetail>> {
    let found = match state.engine_opt() {
        Some(engine) => engine.get_team_activity_message(&id).await?,
        None => {
            let store = AgentMessageStore::new(state.pool());
            match store.get(&id).await? {
                Some(message) => {
                    let (replies, replies_truncated) = store.replies(&id).await?;
                    Some((message, replies, replies_truncated))
                }
                None => None,
            }
        }
    };
    let (message, replies, replies_truncated) =
        found.ok_or_else(|| AppError::NotFound(format!("team activity message {id} not found")))?;
    Ok(Json(TeamActivityDetail {
        message,
        replies,
        replies_truncated,
    }))
}
