//! Read-only API for inspecting persisted inter-agent messages.

use axum::{extract::Query, extract::State, Json};
use rushdino_agent::{AgentMessage, AgentMessageState};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

use crate::{routes::common::TimestampCursor, state::AppState};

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
    exclude_root_source: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamActivityPage {
    items: Vec<AgentMessage>,
    next_cursor: Option<String>,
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
    let offset = tz_offset_mins.unwrap_or(0).clamp(-840, 840);
    // JS getTimezoneOffset() returns minutes behind UTC (e.g. Tokyo UTC+9 is -540).
    let start_utc = start_naive.and_utc() + chrono::Duration::minutes(offset);
    let end_utc = start_utc + chrono::Duration::days(1);
    Ok(Some((
        start_utc.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        end_utc.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    )))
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
    let cursor = query
        .before
        .as_deref()
        .map(|raw| TimestampCursor::decode(raw, "before"))
        .transpose()?;
    let before = cursor
        .as_ref()
        .map(|cursor| (cursor.created_at.as_str(), cursor.id.as_str()));
    let agent_filter =
        crate::workspace_services::optional_bot_filter(&state, query.agent.as_deref()).await?;
    let mut items = match state.engine_opt() {
        Some(engine) => {
            engine
                .list_team_activity_messages_filtered(
                    i64::from(limit) + 1,
                    before,
                    agent_filter.as_deref(),
                    state_filter,
                    since.as_deref(),
                    until.as_deref(),
                    kind_filter,
                    mission_filter,
                    query.exclude_root_source.as_deref(),
                )
                .await?
        }
        None => {
            rushdino_agent::AgentMessageStore::new(state.pool())
                .list_page_filtered(
                    i64::from(limit) + 1,
                    before,
                    agent_filter.as_deref(),
                    state_filter,
                    since.as_deref(),
                    until.as_deref(),
                    kind_filter,
                    mission_filter,
                    query.exclude_root_source.as_deref(),
                )
                .await?
        }
    };

    let has_more = items.len() > limit as usize;
    if has_more {
        items.truncate(limit as usize);
    }
    let next_cursor = has_more.then(|| {
        let last = items.last().expect("non-empty page");
        TimestampCursor {
            created_at: last.created_at.clone(),
            id: last.id.clone(),
        }
        .encode()
    });

    Ok(Json(TeamActivityPage { items, next_cursor }))
}
