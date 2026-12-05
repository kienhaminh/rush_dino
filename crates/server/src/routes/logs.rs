use axum::{extract::Query, extract::State, Json};
use serde::{Deserialize, Serialize};

use rushdino_common::Result;

use crate::{routes::common::TimestampCursor, state::AppState};

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 1000;

#[derive(Debug, Deserialize)]
pub struct LogsQuery {
    pub level: Option<String>,
    pub q: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeLogView {
    pub id: String,
    pub level: String,
    pub target: String,
    pub message: String,
    pub fields: Option<serde_json::Value>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogsResponse {
    pub items: Vec<RuntimeLogView>,
    pub next_cursor: Option<String>,
}

pub async fn get_logs(
    State(state): State<AppState>,
    Query(query): Query<LogsQuery>,
) -> Result<Json<LogsResponse>> {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let requested = i64::try_from(limit + 1).unwrap_or((MAX_LIMIT + 1) as i64);

    let cursor = query
        .cursor
        .as_deref()
        .map(|raw| TimestampCursor::decode(raw, "logs"))
        .transpose()?;
    let rows = state
        .runtime_logs
        .list(
            query.level.as_deref(),
            query.q.as_deref(),
            cursor.as_ref().map(|c| c.created_at.as_str()),
            cursor.as_ref().map(|c| c.id.as_str()),
            requested,
        )
        .await?;

    let has_more = rows.len() > limit;
    let page_rows = if has_more {
        &rows[..limit]
    } else {
        rows.as_slice()
    };
    let next_cursor = page_rows.last().and_then(|last| {
        has_more.then(|| {
            TimestampCursor {
                created_at: last.created_at.clone(),
                id: last.id.clone(),
            }
            .encode()
        })
    });

    let items = page_rows
        .iter()
        .map(|row| RuntimeLogView {
            id: row.id.clone(),
            level: row.level.clone(),
            target: row.target.clone(),
            message: row.message.clone(),
            fields: row
                .fields
                .as_ref()
                .and_then(|raw| serde_json::from_str(raw).ok()),
            created_at: row.created_at.clone(),
        })
        .collect();

    Ok(Json(LogsResponse { items, next_cursor }))
}

#[cfg(test)]
mod tests {
    use crate::routes::common::TimestampCursor;

    #[test]
    fn logs_cursor_round_trips_and_rejects_malformed_values() {
        let encoded = TimestampCursor {
            created_at: "2026-01-01T00:00:00Z".into(),
            id: "abc".into(),
        }
        .encode();
        let decoded = TimestampCursor::decode(&encoded, "logs").unwrap();
        assert_eq!(decoded.created_at, "2026-01-01T00:00:00Z");
        assert_eq!(decoded.id, "abc");
        for bad in ["", "abc", "2026-01-01T00:00:00Z|abc"] {
            assert!(TimestampCursor::decode(bad, "logs").is_err(), "{bad:?}");
        }
    }
}
