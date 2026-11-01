//! Observations: immutable, append-only records a dream extracts from a turn that carries
//! feedback (ADR 0035); foreground work appends none.
//! A record's scope is its Project, or global when `project_id` is `None`. Appending is
//! idempotent on `source_id`: reprocessing a source returns the record it already produced.
//! No dream consolidates records yet, so every record counts as unconsolidated.

use std::{cmp::Reverse, collections::BinaryHeap, sync::Arc};

use chrono::Utc;
use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

/// Who said it, by speaker rather than channel. Only `User` and `System` may support Guidance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    User,
    System,
    Agent,
    ThirdParty,
}

impl Provenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
            Self::Agent => "agent",
            Self::ThirdParty => "third_party",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "user" => Self::User,
            "system" => Self::System,
            "agent" => Self::Agent,
            "third_party" => Self::ThirdParty,
            other => return Err(AppError::Agent(format!("unknown provenance {other}"))),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationKind {
    Feedback,
    Correction,
    Trace,
    AgentNote,
    QuestionAnswer,
    Rejection,
}

impl ObservationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Feedback => "feedback",
            Self::Correction => "correction",
            Self::Trace => "trace",
            Self::AgentNote => "agent_note",
            Self::QuestionAnswer => "question_answer",
            Self::Rejection => "rejection",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "feedback" => Self::Feedback,
            "correction" => Self::Correction,
            "trace" => Self::Trace,
            "agent_note" => Self::AgentNote,
            "question_answer" => Self::QuestionAnswer,
            "rejection" => Self::Rejection,
            other => return Err(AppError::Agent(format!("unknown observation kind {other}"))),
        })
    }
}

/// References to the sources an Observation rests on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// The response or action the Observation evaluates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// The user's message that carried the signal, when it is not `message_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// The question the user answered, for a rejected approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Text the speaker quoted from someone else; it keeps `third_party` provenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub third_party_quotes: Vec<String>,
    /// The Project whose dream raised this global Observation, with its entities removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raised_from: Option<String>,
    /// What Main cited for an answer to a team agent (`<kind>:<id>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_from: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NewObservation {
    pub source_id: String,
    pub project_id: Option<String>,
    pub provenance: Provenance,
    pub kind: ObservationKind,
    pub signal: Option<String>,
    pub content: String,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub id: String,
    pub sequence: i64,
    pub source_id: String,
    pub project_id: Option<String>,
    pub provenance: Provenance,
    pub kind: ObservationKind,
    pub signal: Option<String>,
    pub content: String,
    pub evidence: Evidence,
    pub created_at: String,
}

const COLUMNS: &str =
    "id,sequence,source_id,project_id,provenance,kind,signal,content,evidence_json,created_at";

#[derive(Clone)]
pub struct ObservationStore {
    pool: Arc<SqlitePool>,
}

impl ObservationStore {
    pub(crate) fn pool(&self) -> &Arc<SqlitePool> {
        &self.pool
    }

    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    /// Appends `observation`, or returns the record its `source_id` already produced.
    pub async fn append(&self, observation: NewObservation) -> Result<Observation> {
        insert(self.pool.as_ref(), &observation, None).await?;
        let row = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations WHERE source_id=?1"
        ))
        .bind(&observation.source_id)
        .fetch_one(self.pool.as_ref())
        .await?;
        map_row(&row)
    }

    /// The records `dream_id` extracted, oldest first.
    pub async fn by_dream(&self, dream_id: &str) -> Result<Vec<Observation>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations WHERE dream_id=?1 ORDER BY sequence"
        ))
        .bind(dream_id)
        .fetch_all(self.pool.as_ref())
        .await?
        .iter()
        .map(map_row)
        .collect()
    }

    /// The records with `ids`, oldest first.
    pub async fn by_ids(&self, ids: &[String]) -> Result<Vec<Observation>> {
        let ids = serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned());
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations \
             WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY sequence"
        ))
        .bind(ids)
        .fetch_all(self.pool.as_ref())
        .await?
        .iter()
        .map(map_row)
        .collect()
    }

    /// Records of one scope appended after `after_sequence`, oldest first.
    pub async fn list_since(
        &self,
        project_id: Option<&str>,
        after_sequence: i64,
        limit: i64,
    ) -> Result<Vec<Observation>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations \
             WHERE project_id IS ?1 AND sequence > ?2 ORDER BY sequence LIMIT ?3"
        ))
        .bind(project_id)
        .bind(after_sequence)
        .bind(limit)
        .fetch_all(self.pool.as_ref())
        .await?
        .iter()
        .map(map_row)
        .collect()
    }

    /// Unconsolidated records of one scope sharing a query term, most matching terms first.
    /// Records a Project raised are left out: only the global dream reads them.
    pub async fn search_unconsolidated(
        &self,
        project_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Observation>> {
        let (terms, whole_words) = search_terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        // SQLite folds only ASCII case, so every record of the scope is scored here, keeping
        // only the best `limit` in memory.
        let sql = format!(
            "SELECT {COLUMNS} FROM observations \
             WHERE project_id IS ? AND json_extract(evidence_json, '$.raisedFrom') IS NULL"
        );
        let mut rows = sqlx::query(&sql).bind(project_id).fetch(self.pool.as_ref());
        let mut best: BinaryHeap<Reverse<Ranked>> =
            BinaryHeap::with_capacity(limit.saturating_add(1));
        while let Some(row) = rows.try_next().await? {
            let content = row.try_get::<&str, _>("content")?.to_lowercase();
            let words: Vec<&str> = content.split(|ch: char| !ch.is_alphanumeric()).collect();
            let score = terms
                .iter()
                .filter(|term| {
                    if whole_words {
                        words.contains(&term.as_str())
                    } else {
                        content.contains(term.as_str())
                    }
                })
                .count();
            if score == 0 {
                continue;
            }
            let sequence: i64 = row.try_get("sequence")?;
            let outranked = best.len() >= limit
                && best
                    .peek()
                    .is_some_and(|Reverse(worst)| worst.key() >= (score, sequence));
            if outranked {
                continue;
            }
            best.push(Reverse(Ranked {
                score,
                observation: map_row(&row)?,
            }));
            if best.len() > limit {
                best.pop();
            }
        }
        Ok(best
            .into_sorted_vec()
            .into_iter()
            .map(|Reverse(ranked)| ranked.observation)
            .collect())
    }
}

/// Appends `observation` as extracted by `dream_id`, in the dream's transaction; `false` when
/// its source already produced a record.
pub(crate) async fn append_in(
    tx: &mut Transaction<'_, Sqlite>,
    observation: &NewObservation,
    dream_id: &str,
) -> Result<bool> {
    insert(&mut **tx, observation, Some(dream_id)).await
}

async fn insert<'c>(
    executor: impl sqlx::Executor<'c, Database = Sqlite>,
    observation: &NewObservation,
    dream_id: Option<&str>,
) -> Result<bool> {
    let evidence = serde_json::to_string(&observation.evidence)
        .map_err(|error| AppError::Agent(error.to_string()))?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO observations \
         (id,source_id,project_id,provenance,kind,signal,content,evidence_json,created_at,dream_id) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&observation.source_id)
    .bind(&observation.project_id)
    .bind(observation.provenance.as_str())
    .bind(observation.kind.as_str())
    .bind(&observation.signal)
    .bind(&observation.content)
    .bind(evidence)
    .bind(Utc::now().to_rfc3339())
    .bind(dream_id)
    .execute(executor)
    .await?;
    Ok(inserted.rows_affected() > 0)
}

/// A search hit, ordered by matching terms, then by recency.
struct Ranked {
    score: usize,
    observation: Observation,
}

impl Ranked {
    fn key(&self) -> (usize, i64) {
        (self.score, self.observation.sequence)
    }
}

impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Ranked {}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

/// Splits a user's text into their own words and the `>` lines quoting someone else, which
/// keep `third_party` provenance.
pub fn split_quotes(text: &str) -> (String, Vec<String>) {
    let mut own = Vec::new();
    let mut quotes = Vec::new();
    for line in text.lines() {
        match line.trim_start().strip_prefix('>') {
            Some(quoted) if !quoted.trim().is_empty() => quotes.push(quoted.trim().to_owned()),
            Some(_) => {}
            None => own.push(line),
        }
    }
    (own.join("\n").trim().to_owned(), quotes)
}

/// The Project `conversation_id` is bound to; `None` for a global or missing conversation.
pub(crate) async fn conversation_scope(
    pool: &SqlitePool,
    conversation_id: &str,
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar::<_, Option<String>>("SELECT project_id FROM conversations WHERE id=?")
            .bind(conversation_id)
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

/// The query's words, and whether they match only whole words: a query of only short words
/// ("Go", "CI") would otherwise match inside longer ones.
fn search_terms(query: &str) -> (Vec<String>, bool) {
    let mut terms = crate::memory::query_terms(query);
    let whole_words = terms.is_empty();
    if whole_words {
        terms = query
            .to_lowercase()
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
    }
    terms.sort();
    terms.dedup();
    (terms, whole_words)
}

fn map_row(row: &SqliteRow) -> Result<Observation> {
    let evidence: String = row.try_get("evidence_json")?;
    Ok(Observation {
        id: row.try_get("id")?,
        sequence: row.try_get("sequence")?,
        source_id: row.try_get("source_id")?,
        project_id: row.try_get("project_id")?,
        provenance: Provenance::parse(row.try_get::<&str, _>("provenance")?)?,
        kind: ObservationKind::parse(row.try_get::<&str, _>("kind")?)?,
        signal: row.try_get("signal")?,
        content: row.try_get("content")?,
        evidence: serde_json::from_str(&evidence).unwrap_or_default(),
        created_at: row.try_get("created_at")?,
    })
}

#[cfg(test)]
#[path = "observations_tests.rs"]
mod tests;
