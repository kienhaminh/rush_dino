//! The log of questions team agents asked Main (ADR 0035): what Main answered, the sources it
//! cited and their provenance. Dreams read it to record each question and answer as an
//! Observation. A question waits for the user at most once per scope at a time; one the user
//! declined rests for a cooldown before it may reach the user again.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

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

/// Who asked, and where.
#[derive(Debug, Clone)]
pub struct Asker {
    pub project_id: Option<String>,
    pub agent_id: String,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
}

const COLUMNS: &str = "id,sequence,project_id,agent_id,conversation_id,run_id,question,status,\
     answer,provenance,sources_json,input_request_id";

/// The question as compared for repeats: its lowercase words, without sentence punctuation at
/// their ends; symbols such as `+` and `#` stay, so `C++` and `C#` differ.
pub fn key_of(question: &str) -> String {
    question
        .to_lowercase()
        .split_whitespace()
        .map(|word| word.trim_end_matches(['.', '?', '!', ',', ';', ':']))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The least trusted of `provenances`; `None` when there are none.
pub fn least_trusted(provenances: impl IntoIterator<Item = Provenance>) -> Option<Provenance> {
    let rank = |provenance: &Provenance| match provenance {
        Provenance::ThirdParty => 0,
        Provenance::Agent => 1,
        Provenance::System => 2,
        Provenance::User => 3,
    };
    provenances.into_iter().min_by_key(rank)
}

#[derive(Clone)]
pub struct MainQuestions {
    pool: SqlitePool,
}

impl MainQuestions {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Logs a question Main answered with `answer` from `sources`.
    pub async fn answered(
        &self,
        asker: &Asker,
        question: &str,
        answer: &str,
        sources: &[Source],
    ) -> Result<()> {
        let provenance = least_trusted(sources.iter().map(|source| source.provenance));
        self.insert(
            asker,
            question,
            "answered",
            Some(answer),
            provenance,
            sources,
            None,
        )
        .await?;
        Ok(())
    }

    /// Logs `question` as escalated to the user through input request `request_id`; `None`
    /// when it already waits for the user in this scope.
    pub async fn escalate(
        &self,
        asker: &Asker,
        question: &str,
        request_id: &str,
    ) -> Result<Option<String>> {
        self.insert(
            asker,
            question,
            "escalated",
            None,
            None,
            &[],
            Some(request_id),
        )
        .await
    }

    /// Records the user's `answer` to escalated question `id`.
    pub async fn resolve(&self, id: &str, answer: &str, request_id: &str) -> Result<()> {
        let sources = vec![Source {
            kind: "user".to_owned(),
            id: request_id.to_owned(),
            text: answer.to_owned(),
            provenance: Provenance::User,
        }];
        sqlx::query(
            "UPDATE main_questions SET status='answered', answer=?2, provenance='user', \
             sources_json=?3, answered_at=?4 WHERE id=?1",
        )
        .bind(id)
        .bind(answer)
        .bind(encode(&sources)?)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Marks escalated question `id` as dismissed by the user.
    pub async fn dismiss(&self, id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE main_questions SET status='unanswered', answered_at=?2 WHERE id=?1 \
             AND status='escalated'",
        )
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Forgets escalated question `id` whose request never reached the user.
    pub async fn withdraw(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM main_questions WHERE id=?1 AND status='escalated'")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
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

    /// The newest answer to the question with `key` in the scope of `project_id`, else in the
    /// global scope.
    pub async fn earlier_answer(
        &self,
        project_id: Option<&str>,
        key: &str,
    ) -> Result<Option<MainQuestion>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM main_questions WHERE (project_id IS ?1 OR project_id IS NULL) \
             AND question_key=?2 AND status='answered' \
             ORDER BY project_id IS NULL, sequence DESC LIMIT 1"
        ))
        .bind(project_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(map_row)
        .transpose()
    }

    /// The escalation of the question with `key` in the scope of `project_id` that waits for
    /// the user, or that the user declined after `declined_since`.
    pub async fn open_escalation(
        &self,
        project_id: Option<&str>,
        key: &str,
        declined_since: DateTime<Utc>,
    ) -> Result<Option<MainQuestion>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM main_questions WHERE project_id IS ?1 AND question_key=?2 \
             AND (status='escalated' OR (status='unanswered' AND answered_at > ?3)) \
             ORDER BY sequence DESC LIMIT 1"
        ))
        .bind(project_id)
        .bind(key)
        .bind(declined_since.to_rfc3339())
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(map_row)
        .transpose()
    }

    /// Answered questions of the scope of `project_id`, newest first, at most `limit`.
    pub async fn answers(&self, project_id: Option<&str>, limit: i64) -> Result<Vec<MainQuestion>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM main_questions WHERE project_id IS ?1 AND status='answered' \
             ORDER BY sequence DESC LIMIT ?2"
        ))
        .bind(project_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(map_row)
        .collect()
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

    #[allow(clippy::too_many_arguments)]
    async fn insert(
        &self,
        asker: &Asker,
        question: &str,
        status: &str,
        answer: Option<&str>,
        provenance: Option<Provenance>,
        sources: &[Source],
        request_id: Option<&str>,
    ) -> Result<Option<String>> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO main_questions (id,project_id,agent_id,conversation_id,run_id,\
             question,question_key,status,answer,provenance,sources_json,input_request_id,\
             created_at,answered_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        )
        .bind(&id)
        .bind(&asker.project_id)
        .bind(&asker.agent_id)
        .bind(&asker.conversation_id)
        .bind(&asker.run_id)
        .bind(question)
        .bind(key_of(question))
        .bind(status)
        .bind(answer)
        .bind(provenance.map(Provenance::as_str))
        .bind(encode(sources)?)
        .bind(request_id)
        .bind(&now)
        .bind(answer.map(|_| now.clone()))
        .execute(&self.pool)
        .await?;
        Ok((inserted.rows_affected() > 0).then_some(id))
    }
}

/// Forgets questions a stopped server left waiting for the user: their input requests ended with
/// it, so the question may be asked again and later questions reach dreams.
pub async fn withdraw_stale(pool: &SqlitePool) -> Result<u64> {
    Ok(
        sqlx::query("DELETE FROM main_questions WHERE status='escalated'")
            .execute(pool)
            .await?
            .rows_affected(),
    )
}

fn encode(sources: &[Source]) -> Result<String> {
    serde_json::to_string(sources).map_err(|error| AppError::Agent(error.to_string()))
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

#[cfg(test)]
#[path = "main_questions_tests.rs"]
mod tests;
