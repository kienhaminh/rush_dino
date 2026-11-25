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
pub(crate) struct TeamActivityQuery {
    limit: Option<u32>,
    before: Option<String>,
    agent: Option<String>,
    state: Option<String>,
    since: Option<String>,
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

/// Stored times are UTC RFC 3339 text, so `since` is normalized to compare as text.
fn parse_since(value: Option<&str>) -> Result<Option<String>> {
    value
        .map(|value| {
            chrono::DateTime::parse_from_rfc3339(value)
                .map(|at| {
                    at.with_timezone(&chrono::Utc)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                })
                .map_err(|_| invalid_query("since must be an RFC 3339 time"))
        })
        .transpose()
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
    let since = parse_since(query.since.as_deref())?;
    let cursor = query.before.as_deref().map(decode_cursor).transpose()?;
    let before = cursor
        .as_ref()
        .map(|cursor| (cursor.created_at.as_str(), cursor.id.as_str()));
    let mut items = match state.engine_opt() {
        Some(engine) => {
            engine
                .list_team_activity_messages(
                    i64::from(limit) + 1,
                    before,
                    query.agent.as_deref(),
                    state_filter,
                    since.as_deref(),
                )
                .await?
        }
        None => {
            AgentMessageStore::new(state.pool())
                .list_page(
                    i64::from(limit) + 1,
                    before,
                    query.agent.as_deref(),
                    state_filter,
                    since.as_deref(),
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
