use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::{AppError, Result};

use super::{
    cli_fixtures::{CliFixture, CliRecord},
    ExperimentModel,
};

const INPUT_COLUMNS: &str =
    "id, experiment_id, input, project_id, fixtures_json, cli_fixtures_json, created_at";
const TRIAL_COLUMNS: &str = "id, experiment_id, input_id, profile_id, model, epoch_id, repeat_index, conversation_id, trace_id, workspace_path, status, output, error, cli_json, created_at, started_at, finished_at";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialInput {
    pub id: String,
    pub experiment_id: String,
    pub input: String,
    pub project_id: Option<String>,
    /// Recorded results for blocked tools, by tool name.
    pub fixtures: BTreeMap<String, String>,
    /// Answers for the `rushdino` commands the agent runs (ADR 0055).
    pub cli: Vec<CliFixture>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trial {
    pub id: String,
    pub experiment_id: String,
    pub input_id: String,
    /// The model the Trial runs; everything else is the harness of `epoch_id`.
    #[serde(flatten)]
    pub model: ExperimentModel,
    /// The Epoch, current when the Trial was queued, its conversation binds.
    pub epoch_id: String,
    pub repeat_index: i64,
    pub conversation_id: String,
    pub trace_id: String,
    pub workspace_path: Option<String>,
    pub status: String,
    pub output: Option<String>,
    pub error: Option<String>,
    /// The `rushdino` calls the Trial made; `None` until it ends.
    pub cli: Option<CliRecord>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

pub struct TrialStore {
    pool: Arc<SqlitePool>,
}

impl TrialStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn create_input(
        &self,
        experiment_id: &str,
        input: &str,
        project_id: Option<&str>,
        fixtures: &BTreeMap<String, String>,
        cli: &[CliFixture],
    ) -> Result<TrialInput> {
        let id = format!("inp_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO experiment_inputs (id, experiment_id, input, project_id, fixtures_json, cli_fixtures_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(&id)
        .bind(experiment_id)
        .bind(input)
        .bind(project_id)
        .bind(to_json(fixtures)?)
        .bind(to_json(cli)?)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.input(experiment_id, &id).await
    }

    pub async fn input(&self, experiment_id: &str, id: &str) -> Result<TrialInput> {
        let row = sqlx::query(&format!(
            "SELECT {INPUT_COLUMNS} FROM experiment_inputs WHERE experiment_id = ?1 AND id = ?2"
        ))
        .bind(experiment_id)
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("input {id} in experiment {experiment_id}")))?;
        map_input(&row)
    }

    pub async fn inputs(&self, experiment_id: &str) -> Result<Vec<TrialInput>> {
        let rows = sqlx::query(&format!(
            "SELECT {INPUT_COLUMNS} FROM experiment_inputs WHERE experiment_id = ?1 ORDER BY created_at, id"
        ))
        .bind(experiment_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_input).collect()
    }

    pub async fn create_trial(
        &self,
        input: &TrialInput,
        model: &ExperimentModel,
        epoch_id: &str,
        repeat_index: u32,
    ) -> Result<Trial> {
        let id = format!("trial_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO trials (id, experiment_id, input_id, profile_id, model, epoch_id, repeat_index, conversation_id, trace_id, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'queued', ?10)",
        )
        .bind(&id)
        .bind(&input.experiment_id)
        .bind(&input.id)
        .bind(&model.profile_id)
        .bind(&model.model)
        .bind(epoch_id)
        .bind(i64::from(repeat_index))
        .bind(format!("trial:{id}"))
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.trial(&id).await
    }

    pub async fn start(&self, id: &str, workspace_path: &str) -> Result<()> {
        sqlx::query(
            "UPDATE trials SET status = 'running', workspace_path = ?2, started_at = ?3 WHERE id = ?1 AND status = 'queued'",
        )
        .bind(id)
        .bind(workspace_path)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// `status` is `completed`, `failed` or `stopped`. A Trial already ended,
    /// by a discard or the startup sweep, keeps its row.
    pub async fn finish(
        &self,
        id: &str,
        status: &str,
        output: Option<&str>,
        error: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE trials SET status = ?2, output = ?3, error = ?4, finished_at = ?5 WHERE id = ?1 AND status IN ('queued', 'running')",
        )
        .bind(id)
        .bind(status)
        .bind(output)
        .bind(error)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    /// Keeps the `rushdino` calls the Trial made.
    pub async fn record_cli(&self, id: &str, record: &CliRecord) -> Result<()> {
        sqlx::query("UPDATE trials SET cli_json = ?2 WHERE id = ?1")
            .bind(id)
            .bind(to_json(record)?)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    /// Marks every `queued` or `running` Trial (of one Experiment, if given) finished.
    pub async fn end_unfinished(
        &self,
        experiment_id: Option<&str>,
        status: &str,
        error: &str,
    ) -> Result<u64> {
        let done = sqlx::query(
            "UPDATE trials SET status = ?1, error = ?2, finished_at = ?3 WHERE status IN ('queued', 'running') AND (?4 IS NULL OR experiment_id = ?4)",
        )
        .bind(status)
        .bind(error)
        .bind(Utc::now().to_rfc3339())
        .bind(experiment_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn experiment_trial_ids(&self, experiment_id: &str) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar("SELECT id FROM trials WHERE experiment_id = ?1")
                .bind(experiment_id)
                .fetch_all(self.pool.as_ref())
                .await?,
        )
    }

    pub async fn record_apply(
        &self,
        trial: &Trial,
        target_path: &str,
        report: &serde_json::Value,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO trial_applies (id, experiment_id, trial_id, target_path, report_json, applied_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(format!("apl_{}", uuid::Uuid::new_v4().simple()))
        .bind(&trial.experiment_id)
        .bind(&trial.id)
        .bind(target_path)
        .bind(report.to_string())
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    pub async fn trial(&self, id: &str) -> Result<Trial> {
        let row = sqlx::query(&format!("SELECT {TRIAL_COLUMNS} FROM trials WHERE id = ?1"))
            .bind(id)
            .fetch_optional(self.pool.as_ref())
            .await?
            .ok_or_else(|| AppError::NotFound(format!("trial {id}")))?;
        map_trial(&row)
    }

    pub async fn trials(&self, input_id: &str) -> Result<Vec<Trial>> {
        let rows = sqlx::query(&format!(
            "SELECT {TRIAL_COLUMNS} FROM trials WHERE input_id = ?1 ORDER BY rowid"
        ))
        .bind(input_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter().map(map_trial).collect()
    }

    pub async fn cached_response(
        &self,
        input_id: &str,
        tool: &str,
        key: &str,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT response FROM trial_web_cache WHERE input_id = ?1 AND tool = ?2 AND request_key = ?3",
        )
        .bind(input_id)
        .bind(tool)
        .bind(key)
        .fetch_optional(self.pool.as_ref())
        .await?)
    }

    pub async fn cache_response(
        &self,
        input_id: &str,
        tool: &str,
        key: &str,
        response: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO trial_web_cache (input_id, tool, request_key, response, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(input_id)
        .bind(tool)
        .bind(key)
        .bind(response)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }
}

fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| AppError::Agent(e.to_string()))
}

fn map_input(row: &SqliteRow) -> Result<TrialInput> {
    Ok(TrialInput {
        id: row.try_get("id")?,
        experiment_id: row.try_get("experiment_id")?,
        input: row.try_get("input")?,
        project_id: row.try_get("project_id")?,
        fixtures: serde_json::from_str(&row.try_get::<String, _>("fixtures_json")?)
            .map_err(|e| AppError::Agent(format!("fixtures decode: {e}")))?,
        cli: serde_json::from_str(&row.try_get::<String, _>("cli_fixtures_json")?)
            .map_err(|e| AppError::Agent(format!("CLI fixtures decode: {e}")))?,
        created_at: row.try_get("created_at")?,
    })
}

fn map_trial(row: &SqliteRow) -> Result<Trial> {
    Ok(Trial {
        id: row.try_get("id")?,
        experiment_id: row.try_get("experiment_id")?,
        input_id: row.try_get("input_id")?,
        model: ExperimentModel {
            profile_id: row.try_get("profile_id")?,
            model: row.try_get("model")?,
        },
        epoch_id: row.try_get("epoch_id")?,
        repeat_index: row.try_get("repeat_index")?,
        conversation_id: row.try_get("conversation_id")?,
        trace_id: row.try_get("trace_id")?,
        workspace_path: row.try_get("workspace_path")?,
        status: row.try_get("status")?,
        output: row.try_get("output")?,
        error: row.try_get("error")?,
        cli: row
            .try_get::<Option<String>, _>("cli_json")?
            .map(|json| serde_json::from_str(&json))
            .transpose()
            .map_err(|e| AppError::Agent(format!("trial CLI calls decode: {e}")))?,
        created_at: row.try_get("created_at")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}
