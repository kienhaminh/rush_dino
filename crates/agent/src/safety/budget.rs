use chrono::{Duration, SecondsFormat, Utc};
use rushdino_common::{error::RefusalKind, AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use super::Safety;

/// Warning threshold as a fraction of the configured budget (80%).
pub const BUDGET_WARNING_RATIO: f64 = 0.80;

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
        let now = Utc::now();
        let day_start = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .expect("midnight UTC is always valid")
            .and_utc()
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        let week_start = (now - Duration::days(7)).to_rfc3339_opts(SecondsFormat::Secs, true);

        let (daily_spent_usd, weekly_spent_usd) = if limits.daily_budget_usd.is_some()
            || limits.weekly_budget_usd.is_some()
        {
            tokio::try_join!(
                spend_since(&self.pool, &day_start),
                spend_since(&self.pool, &week_start),
            )?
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

        let exceeded = daily_ratio.is_some_and(|r| r >= 1.0)
            || weekly_ratio.is_some_and(|r| r >= 1.0);
        let warning = exceeded
            || daily_ratio.is_some_and(|r| r >= BUDGET_WARNING_RATIO)
            || weekly_ratio.is_some_and(|r| r >= BUDGET_WARNING_RATIO);

        Ok(SpendBudgetStatus {
            daily_spent_usd,
            daily_limit_usd: limits.daily_budget_usd,
            weekly_spent_usd,
            weekly_limit_usd: limits.weekly_budget_usd,
            allow_over_budget: limits.allow_over_budget,
            daily_ratio,
            weekly_ratio,
            exceeded,
            warning,
        })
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

async fn spend_since(pool: &SqlitePool, since: &str) -> Result<f64> {
    let trace_micro: i64 = sqlx::query_scalar(
        "SELECT COALESCE( \
           (SELECT SUM(COALESCE(cost_micro_usd, 0)) FROM trace_spans \
            WHERE kind = 'llm_call' AND julianday(started_at) >= julianday(?1)), \
           0 \
         ) + COALESCE( \
           (SELECT SUM(COALESCE(cost_micro_usd, 0)) FROM trace_purpose_rollups \
            WHERE kind = 'llm_call' AND day > substr(?1, 1, 10) \
              AND day NOT IN (SELECT DISTINCT substr(started_at, 1, 10) FROM trace_spans WHERE kind = 'llm_call')), \
           0 \
         )",
    )
    .bind(since)
    .fetch_one(pool)
    .await?;

    let llm_usd = if trace_micro > 0 {
        trace_micro as f64 / 1_000_000.0
    } else {
        let rows = sqlx::query(
            "SELECT provider, model, prompt_tokens, completion_tokens, \
                    COALESCE(cache_read_tokens, 0) AS cache_read_tokens, \
                    COALESCE(cache_write_tokens, 0) AS cache_write_tokens \
             FROM usage_metrics WHERE julianday(created_at) >= julianday(?1)",
        )
        .bind(since)
        .fetch_all(pool)
        .await?;
        let micro: i64 = rows
            .into_iter()
            .map(|row| {
                rushdino_common::pricing::estimate_cost_micro_usd(
                    row.get::<&str, _>("provider"),
                    row.get::<&str, _>("model"),
                    row.get::<i64, _>("prompt_tokens"),
                    row.get::<i64, _>("completion_tokens"),
                    row.get::<i64, _>("cache_read_tokens"),
                    row.get::<i64, _>("cache_write_tokens"),
                )
            })
            .sum();
        micro as f64 / 1_000_000.0
    };

    let service_usd: f64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(estimated_cost_usd), 0.0) FROM service_usage \
         WHERE julianday(created_at) >= julianday(?1)",
    )
    .bind(since)
    .fetch_one(pool)
    .await?;

    Ok(llm_usd + service_usd)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rushdino_common::{config::LimitsConfig, AppError};

    #[tokio::test]
    async fn spend_budget_blocks_until_over_budget_override_enabled() {
        let safety = crate::safety::test_safety().await;
        sqlx::query(
            "INSERT INTO service_usage (service, operation, estimated_cost_usd, created_at) \
             VALUES ('brave', 'search', 1.25, ?1)",
        )
        .bind(Utc::now().to_rfc3339())
        .execute(&safety.pool)
        .await
        .unwrap();

        safety.set_limits(LimitsConfig {
            daily_budget_usd: Some(1.0),
            weekly_budget_usd: Some(5.0),
            allow_over_budget: false,
            ..Default::default()
        });

        let status = safety.budget_status().await.unwrap();
        assert!(status.exceeded);
        assert!(status.warning);
        let err = safety.check_spend_budget().await.unwrap_err();
        assert!(
            matches!(err, AppError::Refused { code: "budget_exceeded", .. }),
            "{err:?}"
        );

        safety.set_limits(LimitsConfig {
            daily_budget_usd: Some(1.0),
            allow_over_budget: true,
            ..Default::default()
        });
        assert!(safety.check_spend_budget().await.is_ok());
    }
}
