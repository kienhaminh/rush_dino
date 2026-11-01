//! The tool activity response summarizes every persisted invocation by its
//! creation time and current outcome, independently of the recent-call view.
use crate::support;
use crate::support::signed::serve;

use chrono::{DateTime, Duration, FixedOffset, NaiveTime, SecondsFormat, TimeZone, Utc};
use serde_json::{json, Value};
use std::path::Path;

fn stamp(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, true)
}

async fn insert_call(
    pool: &sqlx::SqlitePool,
    id: &str,
    tool_name: &str,
    status: &str,
    created_at: &str,
) {
    insert_call_with_quality(
        pool,
        id,
        tool_name,
        status,
        None,
        "not_ready",
        None,
        None,
        None,
        created_at,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn insert_call_with_quality(
    pool: &sqlx::SqlitePool,
    id: &str,
    tool_name: &str,
    status: &str,
    duration_ms: Option<i64>,
    judge_status: &str,
    relevance: Option<f64>,
    arguments_alignment: Option<f64>,
    usefulness: Option<f64>,
    created_at: &str,
) {
    sqlx::query(
        "INSERT INTO tool_invocations \
         (id, tool_call_id, agent_id, provider, model, selection_source, tool_name, status, \
          duration_ms, task_excerpt, arguments_excerpt, judge_status, relevance, \
          arguments_alignment, usefulness, created_at) \
         VALUES (?1, ?2, 'main', 'test', 'model', 'direct', ?3, ?4, ?5, '', '', ?6, ?7, ?8, ?9, ?10)",
    )
    .bind(id)
    .bind(format!("call-{id}"))
    .bind(tool_name)
    .bind(status)
    .bind(duration_ms)
    .bind(judge_status)
    .bind(relevance)
    .bind(arguments_alignment)
    .bind(usefulness)
    .bind(created_at)
    .execute(pool)
    .await
    .expect("insert persisted invocation");
}

async fn metrics(base: &str, query: &str) -> Value {
    let response = reqwest::get(format!("{base}/api/metrics?{query}"))
        .await
        .expect("get metrics");
    assert!(response.status().is_success(), "{}", response.status());
    response.json().await.expect("metrics JSON")
}

#[tokio::test]
async fn tool_activity_aggregates_persisted_outcomes_by_range_and_local_hour() {
    let home = tempfile::tempdir().expect("temp home");
    let app = support::create_test_app(home.path(), vec![], "").await;
    let base = serve(app).await;

    let empty = metrics(&base, "range=7d").await;
    let empty_activity = &empty["toolActivity"];
    assert_eq!(empty_activity["source"], "tool_invocations", "{empty}");
    assert_eq!(empty_activity["timeline"].as_array().map(Vec::len), Some(7));
    assert!(empty_activity["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .all(|bucket| {
            bucket["succeeded"] == 0
                && bucket["failed"] == 0
                && bucket["blocked"] == 0
                && bucket["running"] == 0
        }));
    assert_eq!(empty_activity["hours"], json!([]));
    assert_eq!(empty_activity["tools"], json!([]));
    assert!(empty_activity["firstRecordedAt"].is_null());
    assert!(empty_activity["until"].as_str().is_some());
    assert_eq!(empty["toolOptimization"]["tools"], json!([]), "{empty}");

    let pool = support::server::open_db(home.path()).await;
    let now = Utc::now();
    let utc_midnight = Utc.from_utc_datetime(&now.date_naive().and_time(NaiveTime::MIN));
    let local_offset = FixedOffset::east_opt(5 * 60 * 60 + 30 * 60).unwrap();
    let local_date = now.with_timezone(&local_offset).date_naive();
    let local_noon = NaiveTime::from_hms_opt(12, 0, 0).unwrap();
    let activity_date = if now.with_timezone(&local_offset).time() < local_noon {
        local_date - Duration::days(1)
    } else {
        local_date
    };
    let activity_time = local_offset
        .from_local_datetime(&activity_date.and_time(local_noon))
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let local_midnight = local_offset
        .from_local_datetime(&local_date.and_time(NaiveTime::MIN))
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let chronology_day = now.date_naive() - Duration::days(12);
    let chronology_earliest = Utc.from_utc_datetime(
        &chronology_day
            .and_hms_opt(23, 30, 0)
            .expect("earliest timestamp"),
    );
    let chronology_later = Utc.from_utc_datetime(
        &(chronology_day + Duration::days(1))
            .and_hms_opt(0, 0, 0)
            .expect("later timestamp"),
    );

    for (index, status) in ["succeeded", "failed", "blocked", "running"]
        .into_iter()
        .cycle()
        .take(24)
        .enumerate()
    {
        let measurement = match index {
            0 => Some((Some(0), "evaluated", Some(0.1), Some(0.5), Some(0.7))),
            1 => Some((Some(100), "evaluated", Some(0.8), Some(0.2), Some(0.1))),
            2 => Some((Some(9_000), "evaluated", Some(0.1), Some(0.1), Some(0.1))),
            3 => Some((Some(8_000), "pending", Some(0.0), Some(0.0), Some(0.0))),
            4 => Some((Some(200), "not_ready", None, None, None)),
            5 => Some((Some(300), "not_ready", None, None, None)),
            _ => None,
        };
        if let Some((duration, judge_status, relevance, arguments, usefulness)) = measurement {
            insert_call_with_quality(
                &pool,
                &format!("recent-{index}"),
                "alpha",
                status,
                duration,
                judge_status,
                relevance,
                arguments,
                usefulness,
                &stamp(activity_time),
            )
            .await;
        } else {
            insert_call(
                &pool,
                &format!("recent-{index}"),
                "alpha",
                status,
                &stamp(activity_time),
            )
            .await;
        }
    }
    insert_call(
        &pool,
        "utc-midnight",
        "beta",
        "succeeded",
        &stamp(utc_midnight),
    )
    .await;
    insert_call(
        &pool,
        "before-utc-midnight",
        "beta",
        "failed",
        &stamp(utc_midnight - Duration::seconds(1)),
    )
    .await;
    insert_call(
        &pool,
        "local-midnight",
        "gamma",
        "blocked",
        &stamp(local_midnight),
    )
    .await;
    insert_call(
        &pool,
        "before-local-midnight",
        "gamma",
        "running",
        &stamp(local_midnight - Duration::seconds(1)),
    )
    .await;
    let older = stamp(now - Duration::days(8));
    insert_call(&pool, "older", "beta", "failed", &older).await;
    let earliest_offset = chronology_earliest
        .with_timezone(&FixedOffset::east_opt(2 * 60 * 60).unwrap())
        .to_rfc3339_opts(SecondsFormat::Secs, false);
    insert_call(&pool, "earliest-offset", "beta", "failed", &earliest_offset).await;
    insert_call(
        &pool,
        "chronologically-later",
        "beta",
        "succeeded",
        &stamp(chronology_later),
    )
    .await;
    insert_call(
        &pool,
        "future",
        "beta",
        "running",
        &stamp(now + Duration::days(1)),
    )
    .await;
    let utc = metrics(&base, "range=7d&tzOffsetMinutes=0").await;
    let activity = &utc["toolActivity"];
    assert_eq!(
        activity["tools"],
        json!(["alpha", "beta", "gamma"]),
        "{utc}"
    );
    assert_eq!(activity["firstRecordedAt"], earliest_offset, "{utc}");
    assert_eq!(
        activity["until"].as_str().map(|value| value.ends_with('Z')),
        Some(true),
        "{utc}"
    );
    assert_eq!(activity["timeline"].as_array().map(Vec::len), Some(7));
    let utc_days = activity["timeline"].as_array().unwrap();
    assert!(utc_days
        .iter()
        .any(|bucket| bucket["bucket"] == now.date_naive().to_string()));
    assert!(utc_days
        .iter()
        .any(|bucket| { bucket["bucket"] == (now.date_naive() - Duration::days(1)).to_string() }));
    assert_eq!(activity["hours"].as_array().map(Vec::len), Some(4));
    let utc_midnight_hour = activity["hours"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cell| cell["date"] == now.date_naive().to_string() && cell["hour"] == 0)
        .expect("UTC midnight cell");
    assert_eq!(utc_midnight_hour["succeeded"], 1);

    let optimization = &utc["toolOptimization"];
    let alpha = optimization["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "alpha")
        .expect("alpha optimization metrics");
    assert_eq!(
        alpha["calls"], 24,
        "all persisted calls, beyond recent-call limit: {utc}"
    );
    assert_eq!(alpha["succeeded"], 6);
    assert_eq!(alpha["failed"], 6);
    assert_eq!(alpha["blocked"], 6);
    assert_eq!(alpha["running"], 6);
    assert_eq!(
        alpha["timedCalls"], 4,
        "only succeeded/failed calls with nonnegative durations count"
    );
    assert_eq!(alpha["totalDurationMs"], 600);
    assert_eq!(
        alpha["p95DurationMs"], 300,
        "nearest-rank p95 includes a measured zero and excludes missing/blocked/running durations"
    );
    assert_eq!(
        alpha["quality"],
        json!([{
            "bucket": activity_time.format("%Y-%m-%d").to_string(),
            "calls": 24,
            "judged": 3,
            "irrelevant": 2,
            "argumentMismatch": 2,
            "unhelpful": 2,
        }]),
        "quality denominators and low-score counts use evaluated records only: {utc}"
    );
    let beta = optimization["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "beta")
        .expect("beta optimization metrics");
    assert_eq!(
        beta["calls"], 2,
        "future and older calls are outside the seven-day window: {utc}"
    );
    assert_eq!(beta["timedCalls"], 0);
    assert!(beta["p95DurationMs"].is_null());
    assert!(beta["totalDurationMs"].is_null());

    let local = metrics(&base, "range=7d&tzOffsetMinutes=330").await;
    let local_activity = &local["toolActivity"];
    let local_midnight_cells = local_activity["hours"].as_array().unwrap();
    let local_day = local_midnight
        .with_timezone(&local_offset)
        .date_naive()
        .to_string();
    let prior_day = (local_midnight - Duration::seconds(1))
        .with_timezone(&local_offset)
        .date_naive()
        .to_string();
    assert!(local_midnight_cells
        .iter()
        .any(|cell| { cell["date"] == local_day && cell["hour"] == 0 && cell["blocked"] == 1 }));
    assert!(local_midnight_cells
        .iter()
        .any(|cell| { cell["date"] == prior_day && cell["hour"] == 23 && cell["running"] == 1 }));
    let local_optimization = &local["toolOptimization"]["tools"];
    let beta_local = local_optimization
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "beta")
        .expect("beta optimization metrics in local window");
    let utc_midnight_local_day = utc_midnight
        .with_timezone(&local_offset)
        .format("%Y-%m-%d")
        .to_string();
    assert!(
        beta_local["quality"]
            .as_array()
            .unwrap()
            .iter()
            .any(|bucket| { bucket["bucket"] == utc_midnight_local_day && bucket["calls"] == 2 }),
        "quality buckets use the requested local offset: {local}"
    );

    let filtered = metrics(&base, "range=7d&tzOffsetMinutes=0&toolName=alpha").await;
    assert_eq!(filtered["toolActivity"]["tools"], activity["tools"]);
    assert_eq!(
        filtered["toolActivity"]["firstRecordedAt"],
        activity["firstRecordedAt"]
    );
    assert_eq!(
        filtered["toolActivity"]["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                b["succeeded"].as_i64().unwrap_or_default()
                    + b["failed"].as_i64().unwrap_or_default()
                    + b["blocked"].as_i64().unwrap_or_default()
                    + b["running"].as_i64().unwrap_or_default()
            })
            .sum::<i64>(),
        24
    );
    assert_eq!(filtered["totals"], utc["totals"]);
    assert_eq!(filtered["tools"], utc["tools"]);
    assert_eq!(filtered["timeline"], utc["timeline"]);
    assert_eq!(filtered["toolOptimization"], utc["toolOptimization"]);

    let thirty_days = metrics(&base, "range=30d&tzOffsetMinutes=0").await;
    assert_eq!(
        thirty_days["toolActivity"]["tools"],
        json!(["alpha", "beta", "gamma"])
    );
    let old_day = (now - Duration::days(8)).date_naive().to_string();
    let old_bucket = thirty_days["toolActivity"]["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bucket| bucket["bucket"] == old_day)
        .expect("older call appears in 30-day range");
    assert_eq!(old_bucket["failed"], 1);
    assert_eq!(
        thirty_days["toolActivity"]["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                b["succeeded"].as_i64().unwrap_or_default()
                    + b["failed"].as_i64().unwrap_or_default()
                    + b["blocked"].as_i64().unwrap_or_default()
                    + b["running"].as_i64().unwrap_or_default()
            })
            .sum::<i64>(),
        31,
        "calls older than 7d are included and future calls excluded: {thirty_days}"
    );

    let hourly_time = now - Duration::hours(2);
    insert_call_with_quality(
        &pool,
        "hourly-optimization",
        "hourly",
        "succeeded",
        Some(0),
        "evaluated",
        Some(0.9),
        Some(0.8),
        Some(0.7),
        &stamp(hourly_time),
    )
    .await;
    let hourly = metrics(&base, "range=24h&tzOffsetMinutes=330").await;
    let hourly_tool = hourly["toolOptimization"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "hourly")
        .expect("hourly optimization metrics");
    assert_eq!(
        hourly_tool["quality"][0]["bucket"],
        hourly_time
            .with_timezone(&local_offset)
            .format("%Y-%m-%dT%H:00")
            .to_string(),
        "24-hour quality buckets use the local hour: {hourly}"
    );

    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tool_activity_metrics.json");
    std::fs::write(
        artifact,
        serde_json::to_vec_pretty(&json!({
            "utc": utc["toolActivity"],
            "local": local_activity,
            "filtered": filtered["toolActivity"],
            "thirtyDays": thirty_days["toolActivity"],
            "toolOptimization": utc["toolOptimization"],
        }))
        .unwrap(),
    )
    .expect("write metrics artifact");
}
