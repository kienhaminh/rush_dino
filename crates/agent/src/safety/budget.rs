use chrono::{Duration, SecondsFormat, Utc};
use rushdino_common::{error::RefusalKind, AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use super::Safety;

/// Warning threshold as a fraction of the configured budget (80%).
pub const BUDGET_WARNING_RATIO: f64 = 0.80;
/// Cache spend budget computations briefly to avoid re-scanning SQLite on every poll.
const BUDGET_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpendBudgetStatus {
    pub daily_spent_usd: f64,
    pub daily_limit_usd: Option<f64>,
    pub weekly_spent_usd: f64,
    pub weekly_limit_usd: Option<f64>,
    pub allow_over_budget: bool,
    pub daily_ratio: Option<f64>,
    pub weekly_ratio: Option<f64>,
    pub exceeded: bool,
    pub warning: bool,
}

impl Safety {
    /// Computes current UTC daily and rolling 7-day spend against configured USD limits.
    pub async fn budget_status(&self) -> Result<SpendBudgetStatus> {
        let limits = self.limits();
        if let Some((cached_at, cached)) = self.budget_cache.lock().await.as_ref() {
            if cached_at.elapsed() < BUDGET_CACHE_TTL
                && cached.daily_limit_usd == limits.daily_budget_usd
                && cached.weekly_limit_usd == limits.weekly_budget_usd
                && cached.allow_over_budget == limits.allow_over_budget
            {
                return Ok(cached.clone());
            }
        }
        let now = Utc::now();
        let day_start = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .expect("midnight UTC is always valid")
            .and_utc()
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        let week_start = (now - Duration::days(7)).to_rfc3339_opts(SecondsFormat::Secs, false);

        let (daily_spent_usd, weekly_spent_usd) =
            if limits.daily_budget_usd.is_some() || limits.weekly_budget_usd.is_some() {
                spend_day_and_week(&self.pool, &day_start, &week_start).await?
            } else {
                (0.0, 0.0)
            };

        let daily_ratio = limits
            .daily_budget_usd
            .filter(|limit| *limit > 0.0)
            .map(|limit| daily_spent_usd / limit);
        let weekly_ratio = limits
            .weekly_budget_usd
            .filter(|limit| *limit > 0.0)
            .map(|limit| weekly_spent_usd / limit);

        let exceeded =
            daily_ratio.is_some_and(|r| r >= 1.0) || weekly_ratio.is_some_and(|r| r >= 1.0);
        let warning = exceeded
            || daily_ratio.is_some_and(|r| r >= BUDGET_WARNING_RATIO)
            || weekly_ratio.is_some_and(|r| r >= BUDGET_WARNING_RATIO);

        let status = SpendBudgetStatus {
            daily_spent_usd,
            daily_limit_usd: limits.daily_budget_usd,
            weekly_spent_usd,
            weekly_limit_usd: limits.weekly_budget_usd,
            allow_over_budget: limits.allow_over_budget,
            daily_ratio,
            weekly_ratio,
            exceeded,
            warning,
        };
        *self.budget_cache.lock().await = Some((std::time::Instant::now(), status.clone()));
        Ok(status)
    }

    /// Blocks new autonomous or interactive runs when a configured budget is exceeded and
    /// `allow_over_budget` is false.
    pub async fn check_spend_budget(&self) -> Result<()> {
        let limits = self.limits();
        if limits.daily_budget_usd.is_none() && limits.weekly_budget_usd.is_none() {
            return Ok(());
        }
        let status = self.budget_status().await?;
        if status.exceeded && !status.allow_over_budget {
            let detail = match (status.daily_limit_usd, status.weekly_limit_usd) {
                (Some(daily), _) if status.daily_spent_usd >= daily => format!(
                    "Daily spend budget reached (${:.2} / ${:.2}).",
                    status.daily_spent_usd, daily
                ),
                (_, Some(weekly)) => format!(
                    "Weekly spend budget reached (${:.2} / ${:.2}).",
                    status.weekly_spent_usd, weekly
                ),
                _ => "Configured spend budget reached.".to_owned(),
            };
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "budget_exceeded",
                message: format!(
                    "{detail} Raise limits or enable over-budget override in Settings."
                ),
            });
        }
        Ok(())
    }
}

async fn spend_day_and_week(
    pool: &SqlitePool,
    day_start: &str,
    week_start: &str,
) -> Result<(f64, f64)> {
    let (span_day_micro, span_week_micro): (i64, i64) = sqlx::query_as(
        "SELECT \
           COALESCE(SUM(CASE WHEN started_at >= ?1 THEN COALESCE(cost_micro_usd, 0) ELSE 0 END), 0), \
           COALESCE(SUM(COALESCE(cost_micro_usd, 0)), 0) \
         FROM trace_spans \
         WHERE kind = 'llm_call' AND started_at >= ?2",
    )
    .bind(day_start)
    .bind(week_start)
    .fetch_one(pool)
    .await?;

    let (rollup_day_micro, rollup_week_micro): (i64, i64) = sqlx::query_as(
        "SELECT \
           COALESCE(SUM(CASE WHEN day > substr(?1, 1, 10) THEN COALESCE(cost_micro_usd, 0) ELSE 0 END), 0), \
           COALESCE(SUM(COALESCE(cost_micro_usd, 0)), 0) \
         FROM trace_purpose_rollups \
         WHERE kind = 'llm_call' AND day > substr(?2, 1, 10) \
           AND day NOT IN ( \
               SELECT DISTINCT substr(started_at, 1, 10) \
               FROM trace_spans \
               WHERE kind = 'llm_call' AND started_at >= ?2 \
           )",
    )
    .bind(day_start)
    .bind(week_start)
    .fetch_one(pool)
    .await?;

    let trace_day_micro = span_day_micro + rollup_day_micro;
    let trace_week_micro = span_week_micro + rollup_week_micro;

    let (llm_day_usd, llm_week_usd) = if trace_day_micro > 0 && trace_week_micro > 0 {
        (
            trace_day_micro as f64 / 1_000_000.0,
            trace_week_micro as f64 / 1_000_000.0,
        )
    } else {
        let rows = sqlx::query(
            "SELECT created_at, provider, model, prompt_tokens, completion_tokens, \
                    COALESCE(cache_read_tokens, 0) AS cache_read_tokens, \
                    COALESCE(cache_write_tokens, 0) AS cache_write_tokens \
             FROM usage_metrics WHERE created_at >= ?1",
        )
        .bind(week_start)
        .fetch_all(pool)
        .await?;
        let mut fallback_day = 0i64;
        let mut fallback_week = 0i64;
        for row in rows {
            let cost = rushdino_common::pricing::estimate_cost_micro_usd(
                row.get::<&str, _>("provider"),
                row.get::<&str, _>("model"),
                row.get::<i64, _>("prompt_tokens"),
                row.get::<i64, _>("completion_tokens"),
                row.get::<i64, _>("cache_read_tokens"),
                row.get::<i64, _>("cache_write_tokens"),
            );
            fallback_week += cost;
            if row.get::<&str, _>("created_at") >= day_start {
                fallback_day += cost;
            }
        }
        let day_usd = if trace_day_micro > 0 {
            trace_day_micro as f64 / 1_000_000.0
        } else {
            fallback_day as f64 / 1_000_000.0
        };
        let week_usd = if trace_week_micro > 0 {
            trace_week_micro as f64 / 1_000_000.0
        } else {
            fallback_week as f64 / 1_000_000.0
        };
        (day_usd, week_usd)
    };

    let (service_day_usd, service_week_usd): (f64, f64) = sqlx::query_as(
        "SELECT \
           COALESCE(SUM(CASE WHEN created_at >= ?1 THEN estimated_cost_usd ELSE 0.0 END), 0.0), \
           COALESCE(SUM(estimated_cost_usd), 0.0) \
         FROM service_usage \
         WHERE created_at >= ?2",
    )
    .bind(day_start)
    .bind(week_start)
    .fetch_one(pool)
    .await?;

    Ok((
        llm_day_usd + service_day_usd,
        llm_week_usd + service_week_usd,
    ))
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
