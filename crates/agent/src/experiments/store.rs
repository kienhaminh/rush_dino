use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::{AppError, RefusalKind, Result};

use super::{refused, variant_id, VariantSpec, VariantView, CODE_VARIANT_IN_USE};
use crate::tracing::breakdown::PrefixTokens;

const VARIANT_COLUMNS: &str = "v.id, v.digest, v.spec_json, v.epoch_id, v.tokens_json, v.created_at, v.used_at, e.digest AS snapshot_digest, e.tool_digest, l.name, l.archived_at";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Experiment {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: String,
    pub archived_at: Option<String>,
}

/// A Variant row, before it is linked to an Experiment.
pub struct VariantRecord {
    pub spec: VariantSpec,
    pub digest: String,
    pub epoch_id: String,
    pub tokens: PrefixTokens,
}

pub struct ExperimentStore {
    pool: Arc<SqlitePool>,
}

impl ExperimentStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn create_experiment(&self, name: &str, description: &str) -> Result<Experiment> {
        let id = format!("exp_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO experiments (id, name, description, created_at) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(&id)
        .bind(name)
        .bind(description)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.experiment(&id).await
    }

    pub async fn list_experiments(&self) -> Result<Vec<Experiment>> {
        let rows = sqlx::query(
            "SELECT id, name, description, created_at, archived_at FROM experiments ORDER BY created_at DESC, id",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_experiment).collect()
    }

    pub async fn experiment(&self, id: &str) -> Result<Experiment> {
        let row = sqlx::query(
            "SELECT id, name, description, created_at, archived_at FROM experiments WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("experiment {id}")))?;
        map_experiment(&row)
    }

    pub async fn archive_experiment(&self, id: &str) -> Result<Experiment> {
        sqlx::query(
            "UPDATE experiments SET archived_at = ?2 WHERE id = ?1 AND archived_at IS NULL",
        )
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.experiment(id).await
    }

    pub async fn variants(&self, experiment_id: &str) -> Result<Vec<VariantView>> {
        let rows = sqlx::query(&format!(
            "SELECT {VARIANT_COLUMNS} FROM experiment_variants l JOIN variants v ON v.id = l.variant_id JOIN prompt_epochs e ON e.id = v.epoch_id WHERE l.experiment_id = ?1 ORDER BY l.added_at, v.id"
        ))
        .bind(experiment_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_variant).collect()
    }

    pub async fn variant(&self, experiment_id: &str, variant_id: &str) -> Result<VariantView> {
        let row = sqlx::query(&format!(
            "SELECT {VARIANT_COLUMNS} FROM experiment_variants l JOIN variants v ON v.id = l.variant_id JOIN prompt_epochs e ON e.id = v.epoch_id WHERE l.experiment_id = ?1 AND l.variant_id = ?2"
        ))
        .bind(experiment_id)
        .bind(variant_id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| {
            AppError::NotFound(format!("variant {variant_id} in experiment {experiment_id}"))
        })?;
        map_variant(&row)
    }

    /// Links `record` to the Experiment, storing it first unless identical
    /// content exists. `replacing` is unlinked in the same transaction and must
    /// be unused. Returns whether the link is new.
    pub async fn save_variant(
        &self,
        experiment_id: &str,
        name: &str,
        record: &VariantRecord,
        replacing: Option<&str>,
    ) -> Result<(VariantView, bool)> {
        let id = variant_id(&record.digest);
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT OR IGNORE INTO variants (id, digest, spec_json, epoch_id, tokens_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(&id)
        .bind(&record.digest)
        .bind(to_json(&record.spec)?)
        .bind(&record.epoch_id)
        .bind(to_json(&record.tokens)?)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        if let Some(old) = replacing {
            let removed = sqlx::query(
                "DELETE FROM experiment_variants WHERE experiment_id = ?1 AND variant_id = ?2
                 AND NOT EXISTS (SELECT 1 FROM variants WHERE id = ?2 AND used_at IS NOT NULL)",
            )
            .bind(experiment_id)
            .bind(old)
            .execute(&mut *tx)
            .await?;
            if removed.rows_affected() == 0 {
                return Err(store_in_use(old));
            }
        }
        let linked: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM experiment_variants WHERE experiment_id = ?1 AND variant_id = ?2)",
        )
        .bind(experiment_id)
        .bind(&id)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO experiment_variants (experiment_id, variant_id, name, added_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(experiment_id, variant_id) DO UPDATE SET archived_at = NULL",
        )
        .bind(experiment_id)
        .bind(&id)
        .bind(name)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((self.variant(experiment_id, &id).await?, !linked))
    }

    pub async fn archive_variant(
        &self,
        experiment_id: &str,
        variant_id: &str,
    ) -> Result<VariantView> {
        sqlx::query(
            "UPDATE experiment_variants SET archived_at = ?3 WHERE experiment_id = ?1 AND variant_id = ?2 AND archived_at IS NULL",
        )
        .bind(experiment_id)
        .bind(variant_id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.variant(experiment_id, variant_id).await
    }

    /// Freezes the Variant: a Trial ran with it.
    pub async fn mark_used(&self, variant_id: &str) -> Result<()> {
        sqlx::query("UPDATE variants SET used_at = ?2 WHERE id = ?1 AND used_at IS NULL")
            .bind(variant_id)
            .bind(Utc::now().to_rfc3339())
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }
}

pub(crate) fn store_in_use(variant_id: &str) -> AppError {
    refused(
        RefusalKind::Conflict,
        CODE_VARIANT_IN_USE,
        format!("variant {variant_id} has been used by a Trial and cannot change"),
    )
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| AppError::Agent(format!("variant encode: {e}")))
}

fn map_experiment(row: &SqliteRow) -> Result<Experiment> {
    Ok(Experiment {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        created_at: row.try_get("created_at")?,
        archived_at: row.try_get("archived_at")?,
    })
}

fn map_variant(row: &SqliteRow) -> Result<VariantView> {
    let decode = |column: &str| -> Result<String> { Ok(row.try_get::<String, _>(column)?) };
    let spec = serde_json::from_str(&decode("spec_json")?)
        .map_err(|e| AppError::Agent(format!("variant spec decode: {e}")))?;
    let tokens = serde_json::from_str(&decode("tokens_json")?)
        .map_err(|e| AppError::Agent(format!("variant tokens decode: {e}")))?;
    Ok(VariantView {
        id: decode("id")?,
        name: decode("name")?,
        digest: decode("digest")?,
        epoch_id: decode("epoch_id")?,
        snapshot_digest: decode("snapshot_digest")?,
        tool_digest: decode("tool_digest")?,
        spec,
        tokens,
        used_at: row.try_get("used_at")?,
        archived_at: row.try_get("archived_at")?,
        created_at: decode("created_at")?,
    })
}
