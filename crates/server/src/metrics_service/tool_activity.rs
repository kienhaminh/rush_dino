use std::collections::BTreeMap;

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqlitePool};

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolActivityMetrics {
    pub timeline: Vec<ToolActivityBucket>,
    pub hours: Vec<ToolActivityHour>,
    pub first_recorded_at: Option<String>,
    pub tools: Vec<String>,
    pub source: &'static str,
    pub until: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolActivityBucket {
    pub bucket: String,
    pub succeeded: i64,
    pub failed: i64,
    pub blocked: i64,
    pub running: i64,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolActivityHour {
    pub date: String,
    pub hour: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub blocked: i64,
    pub running: i64,
}

pub async fn collect(
    pool: &SqlitePool,
    since: &str,
    format: &str,
    modifier: &str,
    bucket_keys: &[String],
    until: &str,
    tool_name: Option<&str>,
) -> Result<ToolActivityMetrics> {
    let rows = sqlx::query(
        "SELECT strftime('%Y-%m-%d', created_at, ?1) AS date, \
                CAST(strftime('%H', created_at, ?1) AS INTEGER) AS hour, \
                status, COUNT(*) AS calls \
         FROM tool_invocations \
         WHERE julianday(created_at) >= julianday(?2) \
           AND julianday(created_at) <= julianday(?3) \
           AND (?4 IS NULL OR tool_name = ?4) \
         GROUP BY date, hour, status \
         ORDER BY date, hour, status",
    )
    .bind(modifier)
    .bind(since)
    .bind(until)
    .bind(tool_name)
    .fetch_all(pool)
    .await?;

    let mut timeline: BTreeMap<String, ToolActivityBucket> = bucket_keys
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
    for row in rows {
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
        let bucket_key = if format == "%Y-%m-%dT%H:00" {
            format!("{date}T{hour:02}:00")
        } else {
            date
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

    let tools = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT tool_name FROM tool_invocations \
         WHERE julianday(created_at) >= julianday(?1) \
           AND julianday(created_at) <= julianday(?2) \
         ORDER BY tool_name",
    )
    .bind(since)
    .bind(until)
    .fetch_all(pool)
    .await?;
    let first_recorded_at = sqlx::query_scalar::<_, String>(
        "SELECT created_at FROM tool_invocations \
         WHERE julianday(created_at) IS NOT NULL \
         ORDER BY julianday(created_at), id LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;

    Ok(ToolActivityMetrics {
        timeline: timeline.into_values().collect(),
        hours: hours.into_values().collect(),
        first_recorded_at,
        tools,
        source: "tool_invocations",
        until: until.to_owned(),
    })
}
