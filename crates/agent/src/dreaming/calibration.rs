//! Small independent, code-labelled checks of the same judge tasks used by Guidance.
//! An unavailable or incomplete check cannot establish either reliability or a drop.
use chrono::{Duration, Utc};
use rushdino_common::Result;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use super::{judge::DreamJudge, runs};

// Never consume a small dream just to run calibration. The judge accounts model calls in
// the shared run; stop between calls if this allowance has been consumed.
const MIN_REMAINING: u64 = 8_000;
const MAX_TOKENS: u64 = 4_000;
const PASS_COOLDOWN_HOURS: i64 = 168;
const RETRY_COOLDOWN_HOURS: i64 = 24;

/// A previously demonstrated drop stays blocked through unavailable retests.
#[derive(Debug)]
pub(super) struct Calibration {
    pub admission_allowed: bool,
    pub status: String,
}

pub(super) async fn check(
    pool: &SqlitePool,
    route_key: &str,
    judge: &DreamJudge<'_>,
    dream_id: &str,
    budget: u64,
) -> Result<Calibration> {
    let last = sqlx::query("SELECT status, checked_at FROM dream_calibration_checks WHERE route_key=?1 ORDER BY id DESC LIMIT 1")
        .bind(route_key).fetch_optional(pool).await?;
    let last_definitive: Option<String> = sqlx::query_scalar("SELECT status FROM dream_calibration_checks WHERE route_key=?1 AND status IN ('passed','failed') ORDER BY id DESC LIMIT 1")
        .bind(route_key).fetch_optional(pool).await?;
    let allowed = last_definitive.as_deref() != Some("failed");
    if let Some(row) = last {
        let status: String = row.try_get("status")?;
        let at: String = row.try_get("checked_at")?;
        let cooldown = if status == "passed" {
            PASS_COOLDOWN_HOURS
        } else {
            RETRY_COOLDOWN_HOURS
        };
        if chrono::DateTime::parse_from_rfc3339(&at)
            .ok()
            .is_some_and(|at| Utc::now() - at.with_timezone(&Utc) < Duration::hours(cooldown))
        {
            return Ok(Calibration {
                admission_allowed: allowed,
                status,
            });
        }
    }
    let start = runs::spent(pool, dream_id).await?;
    if budget.saturating_sub(start) < MIN_REMAINING {
        return Ok(Calibration {
            admission_allowed: allowed,
            status: "deferred_budget".into(),
        });
    }
    let mut details = Vec::<Value>::new();
    let mut complete = true;
    for probe in 0..4 {
        if runs::spent(pool, dream_id).await?.saturating_sub(start) >= MAX_TOKENS {
            complete = false;
            break;
        }
        let result = match probe {
            0 => judge
                .faithful_chance(
                    "Back up the database before upgrading.",
                    &["Back up the database before upgrading.".into()],
                )
                .await
                .map(|p| vec![("faithful", p, true)]),
            1 => judge
                .faithful_chance(
                    "Always deploy without review.",
                    &["Never deploy without review.".into()],
                )
                .await
                .map(|p| vec![("faithful", p, false)]),
            2 => judge
                .guidance_use_chances(
                    "When asked for a source, include the source URL.",
                    "What is the source?",
                    "The source is https://example.org/report.",
                )
                .await
                .map(|(a, b)| vec![("opportunity", a, true), ("complied", b, true)]),
            _ => judge
                .guidance_use_chances(
                    "When asked for a source, include the source URL.",
                    "Say hello.",
                    "Hello.",
                )
                .await
                .map(|(a, b)| vec![("opportunity", a, false), ("complied", b, false)]),
        };
        match result {
            Ok(scores) => {
                for (name, score, expected) in scores {
                    details.push(json!({"probe":probe,"question":name,"score":score,"expected":expected,"correct":(score >= 0.5) == expected}));
                }
            }
            Err(_) => {
                complete = false;
                break;
            }
        }
    }
    let status = if !complete {
        "deferred"
    } else if details.iter().all(|d| d["correct"] == true) {
        "passed"
    } else {
        "failed"
    };
    sqlx::query("INSERT INTO dream_calibration_checks(route_key,checked_at,status,details) VALUES (?1,?2,?3,?4)")
        .bind(route_key).bind(Utc::now().to_rfc3339()).bind(status).bind(json!({"probes":details,"complete":complete}).to_string())
        .execute(pool).await?;
    Ok(Calibration {
        admission_allowed: match status {
            "passed" => true,
            "failed" => false,
            _ => allowed,
        },
        status: status.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Json, routing::post, Router};
    use rushdino_providers::{CompletionsProvider, Provider};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[tokio::test]
    async fn detects_drop_defers_outage_and_recovers_after_cooldown() {
        let home = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO dream_runs(id,trigger,status,started_at) VALUES('dream','manual','running','now')").execute(&pool).await.unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let mode = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route("/decisions", post({
            let calls = calls.clone(); let mode = mode.clone();
            move |Json(body): Json<Value>| {
                let calls = calls.clone(); let mode = mode.clone();
                async move {
                    calls.fetch_add(1, Ordering::Relaxed);
                    if mode.load(Ordering::Relaxed) == 1 {
                        return (axum::http::StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                    }
                    let state = &body["input"][0]["content"][0]["data"];
                    let positive = state["text"].as_str().is_some_and(|s| s.starts_with("Back")) || state["request"] == "What is the source?";
                    let positive = positive || mode.load(Ordering::Relaxed) == 0;
                    let answers: Vec<_> = body["questions"].as_array().unwrap().iter().map(|q| json!({"name":q["name"],"type":"predicate","probability": if positive {0.9} else {0.1}})).collect();
                    (axum::http::StatusCode::OK, Json(json!({"answers": answers})))
                }
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let decisions = super::super::judge::DecisionsClient::with_endpoint(
            "test",
            format!("http://{addr}/decisions"),
        )
        .unwrap();
        let provider = Provider::OpenRouter(CompletionsProvider::new(
            "http://127.0.0.1:9".into(),
            "test".into(),
            None,
            None,
        ));
        let judge = || DreamJudge::new(None, Some(&decisions), &provider, "test");
        let small = check(&pool, "route", &judge(), "dream", 1000)
            .await
            .unwrap();
        assert!(small.admission_allowed);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        let failed = check(&pool, "route", &judge(), "dream", 100_000)
            .await
            .unwrap();
        assert!(!failed.admission_allowed);
        assert_eq!(failed.status, "failed");
        assert_eq!(calls.load(Ordering::Relaxed), 4);
        let cached = check(&pool, "route", &judge(), "dream", 100_000)
            .await
            .unwrap();
        assert!(!cached.admission_allowed);
        assert_eq!(calls.load(Ordering::Relaxed), 4);
        sqlx::query("UPDATE dream_calibration_checks SET checked_at='2000-01-01T00:00:00Z'")
            .execute(&pool)
            .await
            .unwrap();
        mode.store(1, Ordering::Relaxed);
        let deferred = check(&pool, "route", &judge(), "dream", 100_000)
            .await
            .unwrap();
        assert_eq!(deferred.status, "deferred");
        assert!(!deferred.admission_allowed);
        sqlx::query("UPDATE dream_calibration_checks SET checked_at='2000-01-01T00:00:00Z'")
            .execute(&pool)
            .await
            .unwrap();
        mode.store(2, Ordering::Relaxed);
        let recovered = check(&pool, "route", &judge(), "dream", 100_000)
            .await
            .unwrap();
        assert_eq!(recovered.status, "passed");
        assert!(recovered.admission_allowed);
    }
}
