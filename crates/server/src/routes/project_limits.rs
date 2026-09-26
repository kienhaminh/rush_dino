//! Per-Project daily cap overrides; a missing value falls back to `[limits]`.
use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Deserializer};
use sqlx::SqlitePool;

/// `None` leaves a field unchanged; `Some(None)` clears the override.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapOverrides {
    #[serde(default, deserialize_with = "present")]
    pub daily_usd_cap: Option<Option<f64>>,
    #[serde(default, deserialize_with = "present")]
    pub daily_tokens_cap: Option<Option<i64>>,
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

impl CapOverrides {
    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(Some(usd)) = self.daily_usd_cap {
            if !usd.is_finite() || usd < 0.0 {
                return Err(AppError::Validation(
                    "dailyUsdCap must be a non-negative number".into(),
                ));
            }
        }
        if let Some(Some(tokens)) = self.daily_tokens_cap {
            if tokens < 0 {
                return Err(AppError::Validation(
                    "dailyTokensCap must be a non-negative integer".into(),
                ));
            }
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.daily_usd_cap.is_none() && self.daily_tokens_cap.is_none()
    }
}

pub(crate) async fn load(
    pool: &SqlitePool,
    project_id: &str,
) -> Result<(Option<f64>, Option<i64>)> {
    Ok(
        sqlx::query_as("SELECT daily_usd, daily_tokens FROM project_limits WHERE project_id = ?")
            .bind(project_id)
            .fetch_optional(pool)
            .await?
            .unwrap_or((None, None)),
    )
}

pub(crate) async fn store(
    pool: &SqlitePool,
    project_id: &str,
    overrides: &CapOverrides,
) -> Result<(Option<f64>, Option<i64>)> {
    let (usd, tokens) = load(pool, project_id).await?;
    if overrides.is_empty() {
        return Ok((usd, tokens));
    }
    let usd = overrides.daily_usd_cap.unwrap_or(usd);
    let tokens = overrides.daily_tokens_cap.unwrap_or(tokens);
    if usd.is_none() && tokens.is_none() {
        sqlx::query("DELETE FROM project_limits WHERE project_id = ?")
            .bind(project_id)
            .execute(pool)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO project_limits (project_id, daily_usd, daily_tokens, updated_at) \
             VALUES (?, ?, ?, ?) ON CONFLICT(project_id) DO UPDATE SET \
             daily_usd = excluded.daily_usd, daily_tokens = excluded.daily_tokens, \
             updated_at = excluded.updated_at",
        )
        .bind(project_id)
        .bind(usd)
        .bind(tokens)
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await?;
    }
    Ok((usd, tokens))
}
