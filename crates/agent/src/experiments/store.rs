use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::{AppError, Result};

use super::ExperimentModel;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Experiment {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: String,
    pub archived_at: Option<String>,
}

pub struct ExperimentStore {
    pool: Arc<SqlitePool>,
}

impl ExperimentStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn create_experiment(
        &self,
        name: &str,
        description: &str,
        models: &[ExperimentModel],
    ) -> Result<Experiment> {
        let id = format!("exp_{}", uuid::Uuid::new_v4().simple());
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO experiments (id, name, description, created_at) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(&id)
        .bind(name)
        .bind(description)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
        insert_models(&mut tx, &id, models).await?;
        tx.commit().await?;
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

    pub async fn models(&self, experiment_id: &str) -> Result<Vec<ExperimentModel>> {
        let rows = sqlx::query(
            "SELECT profile_id, model FROM experiment_models WHERE experiment_id = ?1 ORDER BY position",
        )
        .bind(experiment_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter()
            .map(|row| {
                Ok(ExperimentModel {
                    profile_id: row.try_get("profile_id")?,
                    model: row.try_get("model")?,
                })
            })
            .collect()
    }

    /// Replaces the Experiment's models; Trials keep the model they ran.
    pub async fn set_models(&self, experiment_id: &str, models: &[ExperimentModel]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM experiment_models WHERE experiment_id = ?1")
            .bind(experiment_id)
            .execute(&mut *tx)
            .await?;
        insert_models(&mut tx, experiment_id, models).await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn insert_models(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    experiment_id: &str,
    models: &[ExperimentModel],
) -> Result<()> {
    for (position, model) in models.iter().enumerate() {
        sqlx::query(
            "INSERT INTO experiment_models (experiment_id, position, profile_id, model) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(experiment_id)
        .bind(position as i64)
        .bind(&model.profile_id)
        .bind(&model.model)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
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
