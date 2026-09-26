use chrono::Utc;
use serde::{de::DeserializeOwned, Serialize};
use sqlx::{sqlite::SqliteRow, Row};

use rushdino_common::{AppError, RefusalKind, Result};

use super::{
    promotion::{
        Change, FileChange, Promotion, PromotionStatus, Tier, CODE_NOT_APPLIED, CODE_NOT_PENDING,
    },
    refused, TrialStore,
};

const COLUMNS: &str = "id, experiment_id, variant_id, tier, status, changes_json, verdict_input_ids_json, files_json, digest_before, digest_after, created_at, decided_at, reverted_at";

impl TrialStore {
    /// Inputs whose verdict names a Trial of `variant_id` as winner.
    pub async fn winning_inputs(
        &self,
        experiment_id: &str,
        variant_id: &str,
    ) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT v.input_id FROM trial_verdicts v JOIN trials t ON t.id = v.winner_trial_id
             WHERE v.experiment_id = ?1 AND t.variant_id = ?2 ORDER BY v.decided_at",
        )
        .bind(experiment_id)
        .bind(variant_id)
        .fetch_all(self.pool())
        .await?)
    }

    pub async fn create_promotion(
        &self,
        experiment_id: &str,
        variant_id: &str,
        tier: Tier,
        changes: &[Change],
        verdict_input_ids: &[String],
    ) -> Result<Promotion> {
        let id = format!("prm_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO variant_promotions (id, experiment_id, variant_id, tier, status, changes_json, verdict_input_ids_json, created_at)
             VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?6, ?7)",
        )
        .bind(&id)
        .bind(experiment_id)
        .bind(variant_id)
        .bind(tier.as_str())
        .bind(to_json(&changes)?)
        .bind(to_json(&verdict_input_ids)?)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await?;
        self.promotion(&id).await
    }

    pub async fn promotion(&self, id: &str) -> Result<Promotion> {
        let row = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM variant_promotions WHERE id = ?1"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("promotion {id}")))?;
        map_promotion(&row)
    }

    /// Newest first.
    pub async fn promotions(&self) -> Result<Vec<Promotion>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM variant_promotions ORDER BY created_at DESC"
        ))
        .fetch_all(self.pool())
        .await?
        .iter()
        .map(map_promotion)
        .collect()
    }

    pub async fn mark_promotion_applied(
        &self,
        id: &str,
        files: &[FileChange],
        digest_before: &str,
    ) -> Result<()> {
        let done = sqlx::query(
            "UPDATE variant_promotions SET status = 'applied', files_json = ?2, digest_before = ?3, decided_at = ?4
             WHERE id = ?1 AND status = 'pending'",
        )
        .bind(id)
        .bind(to_json(&files)?)
        .bind(digest_before)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await?;
        expect_one(done.rows_affected(), CODE_NOT_PENDING, id, "pending")
    }

    pub async fn set_promotion_digest_after(&self, id: &str, digest: &str) -> Result<()> {
        sqlx::query("UPDATE variant_promotions SET digest_after = ?2 WHERE id = ?1")
            .bind(id)
            .bind(digest)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn mark_promotion_rejected(&self, id: &str) -> Result<()> {
        let done = sqlx::query(
            "UPDATE variant_promotions SET status = 'rejected', decided_at = ?2 WHERE id = ?1 AND status = 'pending'",
        )
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await?;
        expect_one(done.rows_affected(), CODE_NOT_PENDING, id, "pending")
    }

    pub async fn mark_promotion_reverted(&self, id: &str) -> Result<()> {
        let done = sqlx::query(
            "UPDATE variant_promotions SET status = 'reverted', reverted_at = ?2 WHERE id = ?1 AND status = 'applied'",
        )
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await?;
        expect_one(done.rows_affected(), CODE_NOT_APPLIED, id, "applied")
    }
}

fn expect_one(rows: u64, code: &'static str, id: &str, state: &str) -> Result<()> {
    if rows == 1 {
        return Ok(());
    }
    Err(refused(
        RefusalKind::Conflict,
        code,
        format!("promotion {id} is not {state}"),
    ))
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| AppError::Agent(format!("promotion encode: {e}")))
}

fn from_json<T: DeserializeOwned>(raw: &str) -> Result<T> {
    serde_json::from_str(raw).map_err(|e| AppError::Agent(format!("promotion decode: {e}")))
}

fn map_promotion(row: &SqliteRow) -> Result<Promotion> {
    let experiment_id: String = row.try_get("experiment_id")?;
    Ok(Promotion {
        id: row.try_get("id")?,
        results_path: format!("/api/experiments/{experiment_id}/results"),
        experiment_id,
        variant_id: row.try_get("variant_id")?,
        tier: Tier::parse(&row.try_get::<String, _>("tier")?),
        status: PromotionStatus::parse(&row.try_get::<String, _>("status")?),
        changes: from_json(&row.try_get::<String, _>("changes_json")?)?,
        verdict_input_ids: from_json(&row.try_get::<String, _>("verdict_input_ids_json")?)?,
        files: from_json(&row.try_get::<String, _>("files_json")?)?,
        digest_before: row.try_get("digest_before")?,
        digest_after: row.try_get("digest_after")?,
        created_at: row.try_get("created_at")?,
        decided_at: row.try_get("decided_at")?,
        reverted_at: row.try_get("reverted_at")?,
    })
}
