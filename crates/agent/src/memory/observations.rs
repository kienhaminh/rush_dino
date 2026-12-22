//! Observations: immutable, append-only records extracted from feedback (ADR 0035) or recorded
//! explicitly via `memory.note_observation` (`AgentNote`, capped per run; outside-tainted,
//! channel, group, and card contexts always degrade to `ThirdParty`). Only `User` and `System`
//! provenance may support Guidance.
//! Appending is idempotent on `source_id`: reprocessing a source returns the record it already produced.
//! Records at or below `dream_checkpoints.observation_sequence` are consolidated; records past it
//! remain unconsolidated and recallable within their scope.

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
    /// What Main cited for an answer to a team agent (`<kind>:<id>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_from: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NewObservation {
    pub source_id: String,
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
    pub provenance: Provenance,
    pub kind: ObservationKind,
    pub signal: Option<String>,
    pub content: String,
    pub evidence: Evidence,
    pub created_at: String,
}

const COLUMNS: &str =
    "id,sequence,source_id,provenance,kind,signal,content,evidence_json,created_at";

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
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        insert(&mut tx, &observation, None).await?;
        let row = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations WHERE source_id=?1"
        ))
        .bind(&observation.source_id)
        .fetch_one(&mut *tx)
        .await?;
        let obs = map_row(&row)?;
        tx.commit().await?;
        Ok(obs)
    }

    /// Atomically appends a bot-authored `AgentNote` observation with per-run rate limiting
    /// and idempotency on `source_id`.
    pub async fn append_agent_note(
        &self,
        observation: NewObservation,
        run_prefix: &str,
        max_per_run: i64,
    ) -> Result<(Observation, bool)> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(existing) = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations WHERE source_id=?1"
        ))
        .bind(&observation.source_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            let obs = map_row(&existing)?;
            tx.commit().await?;
            return Ok((obs, false));
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM observations WHERE kind='agent_note' AND instr(source_id, ?1) = 1",
        )
        .bind(run_prefix)
        .fetch_one(&mut *tx)
        .await?;
        if count >= max_per_run {
            return Err(AppError::Validation(format!(
                "note_observation limit reached ({max_per_run} per run)"
            )));
        }
        insert(&mut tx, &observation, None).await?;
        let row = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations WHERE source_id=?1"
        ))
        .bind(&observation.source_id)
        .fetch_one(&mut *tx)
        .await?;
        let obs = map_row(&row)?;
        tx.commit().await?;
        Ok((obs, true))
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

    /// Records appended after `after_sequence`, oldest first.
    pub async fn list_since(&self, after_sequence: i64, limit: i64) -> Result<Vec<Observation>> {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM observations \
             WHERE sequence > ?1 ORDER BY sequence LIMIT ?2"
        ))
        .bind(after_sequence)
        .bind(limit)
        .fetch_all(self.pool.as_ref())
        .await?
        .iter()
        .map(map_row)
        .collect()
    }

    /// Unconsolidated records in `scopes` sharing a query term, most matching terms first.
    pub async fn search_unconsolidated(
        &self,
        query: &str,
        limit: usize,
        scopes: &crate::memory_scope::RecallScopes,
    ) -> Result<Vec<Observation>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let (terms, whole_words) = search_terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        // SQLite folds only ASCII case, so only unconsolidated records past the dream checkpoint
        // are streamed and scored here, filtered by `RecallScopes`. An observation from a Space
        // file's chat belongs to that Space.
        let sql = "SELECT o.id, o.sequence, o.source_id, o.provenance, o.kind, o.signal, o.content, \
                    o.evidence_json, o.created_at, c.kind AS conv_kind, \
                    (SELECT sf.space_id FROM space_files sf \
                        WHERE sf.conversation_id = json_extract(o.evidence_json, '$.conversationId') \
                     LIMIT 1) AS space_id \
             FROM shareable_observations o \
             LEFT JOIN conversations c ON c.id = json_extract(o.evidence_json, '$.conversationId') \
             WHERE o.sequence > COALESCE((SELECT observation_sequence FROM dream_checkpoints WHERE singleton = 1), 0)";
        let mut rows = sqlx::query(sql).fetch(self.pool.as_ref());
        let mut candidates: Vec<(usize, Observation, Option<String>, Option<String>)> = Vec::new();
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
            let evidence_raw: &str = row.try_get("evidence_json")?;
            let evidence: Evidence = serde_json::from_str(evidence_raw).unwrap_or_default();
            let conv_kind: Option<String> = row.try_get("conv_kind")?;
            let space_id: Option<String> = row.try_get("space_id")?;
            candidates.push((
                score,
                map_row_with_evidence(&row, evidence)?,
                conv_kind,
                space_id,
            ));
        }
        drop(rows);

        // Resolve indirect Space bindings (`inbox-<bot>@<root>`, `subagent:*`, `routine:*`)
        // after releasing the streaming cursor so single-connection pools cannot deadlock.
        let mut space_cache: std::collections::HashMap<String, Option<String>> =
            std::collections::HashMap::new();
        let mut best: BinaryHeap<Reverse<Ranked>> =
            BinaryHeap::with_capacity(limit.saturating_add(1));
        for (score, observation, conv_kind, mut space_id) in candidates {
            if space_id.as_deref().is_none_or(|s| s.trim().is_empty()) {
                if let Some(conv_id) = observation
                    .evidence
                    .conversation_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Some(cached) = space_cache.get(conv_id) {
                        space_id = cached.clone();
                    } else {
                        let resolved = crate::memory_scope::space_for_conversation(
                            self.pool.as_ref(),
                            conv_id,
                        )
                        .await?;
                        space_cache.insert(conv_id.to_owned(), resolved.clone());
                        space_id = resolved;
                    }
                }
            }
            if !observation_in_scope(
                &observation.evidence,
                conv_kind.as_deref(),
                space_id.as_deref(),
                scopes,
            ) {
                continue;
            }
            let sequence = observation.sequence;
            let outranked = best.len() >= limit
                && best
                    .peek()
                    .is_some_and(|Reverse(worst)| worst.key() >= (score, sequence));
            if outranked {
                continue;
            }
            best.push(Reverse(Ranked { score, observation }));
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

fn observation_in_scope(
    evidence: &Evidence,
    conv_kind: Option<&str>,
    space_id: Option<&str>,
    scopes: &crate::memory_scope::RecallScopes,
) -> bool {
    let conv_id = evidence
        .conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if conv_id.is_some_and(|cid| crate::channel_turn::channel_of_conversation(cid).is_some()) {
        return false;
    }
    if let Some(space) = space_id.map(str::trim).filter(|s| !s.is_empty()) {
        if scopes.project.as_deref() != Some(space) {
            return false;
        }
    }
    let bot_from_conv = conv_id.and_then(|cid| {
        cid.strip_prefix(crate::agent_message_store::INBOX_PREFIX)
            .map(|rest| rest.split('@').next().unwrap_or(rest))
            .filter(|bot| !bot.is_empty())
    });
    let agent_id = evidence
        .agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(bot_from_conv);
    if let Some(bot) = agent_id {
        return scopes.bot.as_deref() == Some(bot);
    }
    conv_kind != Some("agent")
}

/// Appends `observation` as extracted by `dream_id`, in the dream's transaction; `false` when
/// its source already produced a record.
pub async fn append_in(
    tx: &mut Transaction<'_, Sqlite>,
    observation: &NewObservation,
    dream_id: &str,
) -> Result<bool> {
    insert(tx, observation, Some(dream_id)).await
}

async fn insert(
    conn: &mut sqlx::SqliteConnection,
    observation: &NewObservation,
    dream_id: Option<&str>,
) -> Result<bool> {
    let obs_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let evidence = serde_json::to_string(&observation.evidence)
        .map_err(|error| AppError::Agent(error.to_string()))?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO observations \
         (id,source_id,provenance,kind,signal,content,evidence_json,created_at,dream_id) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
    )
    .bind(&obs_id)
    .bind(&observation.source_id)
    .bind(observation.provenance.as_str())
    .bind(observation.kind.as_str())
    .bind(&observation.signal)
    .bind(&observation.content)
    .bind(evidence)
    .bind(&now)
    .bind(dream_id)
    .execute(&mut *conn)
    .await?;
    let changed = inserted.rows_affected() > 0;
    if changed {
        let extractor = rushdino_context::AnchorExtractor::default();
        rushdino_context::sync_observation_in(
            conn,
            &rushdino_context::ObservationGraphRecord {
                id: obs_id,
                provenance: observation.provenance.as_str().to_owned(),
                kind: observation.kind.as_str().to_owned(),
                content: observation.content.clone(),
                agent_id: observation.evidence.agent_id.clone(),
                message_id: observation.evidence.message_id.clone(),
                third_party_quotes: observation.evidence.third_party_quotes.clone(),
                created_at: now,
            },
            &extractor,
        )
        .await?;
    }
    Ok(changed)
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

/// The lowercase words of a recall query that are long enough to match on, in query order.
fn query_terms(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| term.chars().count() >= 3)
        .map(str::to_owned)
        .collect()
}

/// The query's words, and whether they match only whole words: a query of only short words
/// ("Go", "CI") would otherwise match inside longer ones.
fn search_terms(query: &str) -> (Vec<String>, bool) {
    let mut terms = query_terms(query);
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
    map_row_with_evidence(row, serde_json::from_str(&evidence).unwrap_or_default())
}

fn map_row_with_evidence(row: &SqliteRow, evidence: Evidence) -> Result<Observation> {
    Ok(Observation {
        id: row.try_get("id")?,
        sequence: row.try_get("sequence")?,
        source_id: row.try_get("source_id")?,
        provenance: Provenance::parse(row.try_get::<&str, _>("provenance")?)?,
        kind: ObservationKind::parse(row.try_get::<&str, _>("kind")?)?,
        signal: row.try_get("signal")?,
        content: row.try_get("content")?,
        evidence,
        created_at: row.try_get("created_at")?,
    })
}

#[cfg(test)]
#[path = "observations_tests.rs"]
mod tests;
