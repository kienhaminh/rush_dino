use std::collections::{BTreeMap, BTreeSet};

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqliteConnection};

use super::{BucketUnit, Window};

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolActivityMetrics {
    pub timeline: Vec<ToolActivityBucket>,
    pub hours: Vec<ToolActivityHour>,
    pub first_recorded_at: Option<String>,
    pub tools: Vec<String>,
    pub source: &'static str,
    pub until: String,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolActivityBucket {
    pub bucket: String,
    pub succeeded: i64,
    pub failed: i64,
    pub blocked: i64,
    pub running: i64,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolActivityHour {
    pub date: String,
    pub hour: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub blocked: i64,
    pub running: i64,
}

pub(crate) async fn collect(
    conn: &mut SqliteConnection,
    window: &Window,
    tool_name: Option<&str>,
) -> Result<ToolActivityMetrics> {
    let rows = sqlx::query(
        "SELECT tool_name, \
                strftime('%Y-%m-%d', created_at, ?1) AS date, \
                CAST(strftime('%H', created_at, ?1) AS INTEGER) AS hour, \
                status, COUNT(*) AS calls \
         FROM tool_invocations \
         WHERE created_at >= ?2 AND created_at < ?3 \
         GROUP BY tool_name, date, hour, status \
         ORDER BY tool_name, date, hour, status",
    )
    .bind(&window.modifier)
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_all(&mut *conn)
    .await?;

    // Probe MIN(created_at) in O(1) via idx_tool_invocations_created, then bound the
    // unixepoch(..., 'subsec') scan to the earliest 48h window so mixed non-UTC offsets
    // still sort chronologically without scanning all-time history.
    let first_recorded_at = match sqlx::query_scalar::<_, Option<String>>(
        "SELECT MIN(created_at) FROM tool_invocations",
    )
    .fetch_one(&mut *conn)
    .await?
    {
        Some(min_created) => {
            if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(&min_created) {
                let upper_bound = (parsed.with_timezone(&chrono::Utc)
                    + chrono::Duration::hours(48))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                sqlx::query_scalar::<_, String>(
                    "SELECT created_at FROM tool_invocations \
                     WHERE created_at <= ?1 AND unixepoch(created_at, 'subsec') IS NOT NULL \
                     ORDER BY unixepoch(created_at, 'subsec'), id LIMIT 1",
                )
                .bind(&upper_bound)
                .fetch_optional(&mut *conn)
                .await?
            } else {
                sqlx::query_scalar::<_, String>(
                    "SELECT created_at FROM tool_invocations \
                     WHERE unixepoch(created_at, 'subsec') IS NOT NULL \
                     ORDER BY unixepoch(created_at, 'subsec'), id LIMIT 1",
                )
                .fetch_optional(&mut *conn)
                .await?
            }
        }
        None => None,
    };

    let mut timeline: BTreeMap<String, ToolActivityBucket> = window
        .keys
        .iter()
        .map(|key| {
            (
                key.clone(),
                ToolActivityBucket {
                    bucket: key.clone(),
                    ..Default::default()
                },
            )
        })
        .collect();
    let mut hours: BTreeMap<(String, i64), ToolActivityHour> = BTreeMap::new();
    let mut tools = BTreeSet::new();
    for row in rows {
        let name: String = row.get("tool_name");
        tools.insert(name.clone());
        if tool_name.is_some_and(|filter| filter != name) {
            continue;
        }
        let date: String = row.get("date");
        let hour: i64 = row.get("hour");
        let status: String = row.get("status");
        let calls: i64 = row.get("calls");
        let cell = hours
            .entry((date.clone(), hour))
            .or_insert_with(|| ToolActivityHour {
                date: date.clone(),
                hour,
                ..Default::default()
            });
        let bucket_key = match window.unit {
            BucketUnit::Hour => format!("{date}T{hour:02}:00"),
            BucketUnit::Day => date,
        };
        let bucket = timeline.get_mut(&bucket_key);
        match status.as_str() {
            "succeeded" => {
                cell.succeeded += calls;
                if let Some(bucket) = bucket {
                    bucket.succeeded += calls;
                }
            }
            "failed" => {
                cell.failed += calls;
                if let Some(bucket) = bucket {
                    bucket.failed += calls;
                }
            }
            "blocked" => {
                cell.blocked += calls;
                if let Some(bucket) = bucket {
                    bucket.blocked += calls;
                }
            }
            "running" => {
                cell.running += calls;
                if let Some(bucket) = bucket {
                    bucket.running += calls;
                }
            }
            _ => {}
        }
    }

    Ok(ToolActivityMetrics {
        timeline: timeline.into_values().collect(),
        hours: hours.into_values().collect(),
        first_recorded_at,
        tools: tools.into_iter().collect(),
        source: "tool_invocations",
        until: window.until.clone(),
    })
}
