//! Per-Project daily USD cap override; a missing value falls back to `[limits]`.
use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Deserializer};
use sqlx::SqlitePool;

/// `None` leaves the override unchanged; `Some(None)` clears it.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapOverrides {
    #[serde(default, deserialize_with = "present")]
    pub daily_usd_cap: Option<Option<f64>>,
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
        Ok(())
    }
}

pub(crate) async fn load(pool: &SqlitePool, project_id: &str) -> Result<Option<f64>> {
    Ok(
        sqlx::query_scalar("SELECT daily_usd FROM project_limits WHERE project_id = ?")
            .bind(project_id)
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

pub(crate) async fn store(
    pool: &SqlitePool,
    project_id: &str,
    overrides: &CapOverrides,
) -> Result<Option<f64>> {
    let current = load(pool, project_id).await?;
    let Some(usd) = overrides.daily_usd_cap else {
        return Ok(current);
    };
    match usd {
        None => {
            sqlx::query("DELETE FROM project_limits WHERE project_id = ?")
                .bind(project_id)
                .execute(pool)
                .await?;
        }
        Some(usd) => {
            sqlx::query(
                "INSERT INTO project_limits (project_id, daily_usd, updated_at) \
                 VALUES (?, ?, ?) ON CONFLICT(project_id) DO UPDATE SET \
                 daily_usd = excluded.daily_usd, updated_at = excluded.updated_at",
            )
            .bind(project_id)
            .bind(usd)
            .bind(Utc::now().to_rfc3339())
            .execute(pool)
            .await?;
        }
    }
    Ok(usd)
}
