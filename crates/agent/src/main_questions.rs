//! The log of questions team agents once asked Main through `ask_main`, which is gone: team
//! agents now search Memory themselves. Dreams still turn the logged answers into Observations
//! until the log is drained.
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::Result;

use crate::observations::Provenance;

/// What Main cited for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// `memory` (a derived Memory record), `observation`, `question` (an earlier answer in this
    /// log) or `user` (the user's answer to the escalated question).
    pub kind: String,
    pub id: String,
    pub text: String,
    pub provenance: Provenance,
}

#[derive(Debug, Clone)]
pub struct MainQuestion {
    pub id: String,
    pub sequence: i64,
    pub project_id: Option<String>,
    pub agent_id: String,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    pub question: String,
    /// `answered`, `escalated` or `unanswered`.
    pub status: String,
    pub answer: Option<String>,
    pub provenance: Option<Provenance>,
    pub sources: Vec<Source>,
    pub input_request_id: Option<String>,
}

const COLUMNS: &str = "id,sequence,project_id,agent_id,conversation_id,run_id,question,status,\
     answer,provenance,sources_json,input_request_id";

#[derive(Clone)]
pub struct MainQuestions {
    pool: SqlitePool,
}

impl MainQuestions {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Question `id`.
    pub async fn find(&self, id: &str) -> Result<Option<MainQuestion>> {
        sqlx::query(&format!("SELECT {COLUMNS} FROM main_questions WHERE id=?1"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(map_row)
            .transpose()
    }

    /// Questions of the scope of `project_id` logged after `after_sequence`, oldest first.
    pub async fn since(
        &self,
        project_id: Option<&str>,
        after_sequence: i64,
    ) -> Result<Vec<MainQuestion>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM main_questions WHERE project_id IS ?1 AND sequence > ?2 \
             ORDER BY sequence"
        ))
        .bind(project_id)
        .bind(after_sequence)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(map_row)
        .collect()
    }

    /// The newest question of the scope of `project_id`, by sequence.
    pub async fn latest(&self, project_id: Option<&str>) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT COALESCE(MAX(sequence),0) FROM main_questions WHERE project_id IS ?1",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await?)
    }
}

/// Forgets questions a stopped server left waiting for the user, so later questions reach dreams.
pub async fn withdraw_stale(pool: &SqlitePool) -> Result<u64> {
    Ok(
        sqlx::query("DELETE FROM main_questions WHERE status='escalated'")
            .execute(pool)
            .await?
            .rows_affected(),
    )
}

fn map_row(row: &SqliteRow) -> Result<MainQuestion> {
    let provenance: Option<String> = row.try_get("provenance")?;
    let sources: String = row.try_get("sources_json")?;
    Ok(MainQuestion {
        id: row.try_get("id")?,
        sequence: row.try_get("sequence")?,
        project_id: row.try_get("project_id")?,
        agent_id: row.try_get("agent_id")?,
        conversation_id: row.try_get("conversation_id")?,
        run_id: row.try_get("run_id")?,
        question: row.try_get("question")?,
        status: row.try_get("status")?,
        answer: row.try_get("answer")?,
        provenance: provenance.as_deref().map(Provenance::parse).transpose()?,
        sources: serde_json::from_str(&sources).unwrap_or_default(),
        input_request_id: row.try_get("input_request_id")?,
    })
}
