use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Row};

use rushdino_common::{AppError, Result};

use super::TrialStore;

const VERDICT_COLUMNS: &str = "v.input_id, v.experiment_id, v.winner_trial_id, t.variant_id AS winner_variant_id, v.tie, v.rejected_json, v.note, v.decided_at";
const JUDGEMENT_COLUMNS: &str = "id, experiment_id, input_id, profile_id, model, flag, order_json, request, response, preferred_trial_id, tie, reason, status, error, trace_id, created_at";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerdictRequest {
    pub winner_trial_id: Option<String>,
    #[serde(default)]
    pub tie: bool,
    /// Trials whose output the operator gave a 👎.
    #[serde(default)]
    pub rejected_trial_ids: Vec<String>,
    #[serde(default)]
    pub note: String,
}

/// The operator's verdict on one input; the only source of a winner.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub input_id: String,
    pub experiment_id: String,
    pub winner_trial_id: Option<String>,
    pub winner_variant_id: Option<String>,
    pub tie: bool,
    pub rejected_trial_ids: Vec<String>,
    pub note: String,
    pub decided_at: String,
}

/// An advisory blind comparison by a judge model; never a verdict.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Judgement {
    pub id: String,
    pub experiment_id: String,
    pub input_id: String,
    pub profile_id: String,
    pub model: String,
    /// Set when the judge shares a model with a compared Variant.
    pub flag: Option<String>,
    /// Trial ids in the order the judge saw them as candidates 1..n.
    pub order: Vec<String>,
    pub request: String,
    pub response: Option<String>,
    pub preferred_trial_id: Option<String>,
    pub tie: bool,
    pub reason: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub trace_id: String,
    pub created_at: String,
}

impl TrialStore {
    pub async fn save_verdict(
        &self,
        experiment_id: &str,
        input_id: &str,
        request: &VerdictRequest,
    ) -> Result<Verdict> {
        sqlx::query(
            "INSERT INTO trial_verdicts (input_id, experiment_id, winner_trial_id, tie, rejected_json, note, decided_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(input_id) DO UPDATE SET winner_trial_id = ?3, tie = ?4, rejected_json = ?5, note = ?6, decided_at = ?7",
        )
        .bind(input_id)
        .bind(experiment_id)
        .bind(&request.winner_trial_id)
        .bind(request.tie)
        .bind(to_json(&request.rejected_trial_ids)?)
        .bind(request.note.trim())
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await?;
        self.verdict(input_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("verdict for input {input_id}")))
    }

    pub async fn verdict(&self, input_id: &str) -> Result<Option<Verdict>> {
        let row = sqlx::query(&format!(
            "SELECT {VERDICT_COLUMNS} FROM trial_verdicts v LEFT JOIN trials t ON t.id = v.winner_trial_id WHERE v.input_id = ?1"
        ))
        .bind(input_id)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(map_verdict).transpose()
    }

    pub async fn record_judgement(&self, judgement: &Judgement) -> Result<()> {
        sqlx::query(&format!(
            "INSERT INTO trial_judgements ({JUDGEMENT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)"
        ))
        .bind(&judgement.id)
        .bind(&judgement.experiment_id)
        .bind(&judgement.input_id)
        .bind(&judgement.profile_id)
        .bind(&judgement.model)
        .bind(&judgement.flag)
        .bind(to_json(&judgement.order)?)
        .bind(&judgement.request)
        .bind(&judgement.response)
        .bind(&judgement.preferred_trial_id)
        .bind(judgement.tie)
        .bind(&judgement.reason)
        .bind(&judgement.status)
        .bind(&judgement.error)
        .bind(&judgement.trace_id)
        .bind(&judgement.created_at)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn judgements(&self, input_id: &str) -> Result<Vec<Judgement>> {
        let rows = sqlx::query(&format!(
            "SELECT {JUDGEMENT_COLUMNS} FROM trial_judgements WHERE input_id = ?1 ORDER BY created_at, id"
        ))
        .bind(input_id)
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(map_judgement).collect()
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| AppError::Agent(e.to_string()))
}

fn from_json<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T> {
    serde_json::from_str(raw).map_err(|e| AppError::Agent(format!("verdict decode: {e}")))
}

fn map_verdict(row: &SqliteRow) -> Result<Verdict> {
    Ok(Verdict {
        input_id: row.try_get("input_id")?,
        experiment_id: row.try_get("experiment_id")?,
        winner_trial_id: row.try_get("winner_trial_id")?,
        winner_variant_id: row.try_get("winner_variant_id")?,
        tie: row.try_get("tie")?,
        rejected_trial_ids: from_json(&row.try_get::<String, _>("rejected_json")?)?,
        note: row.try_get("note")?,
        decided_at: row.try_get("decided_at")?,
    })
}

fn map_judgement(row: &SqliteRow) -> Result<Judgement> {
    Ok(Judgement {
        id: row.try_get("id")?,
        experiment_id: row.try_get("experiment_id")?,
        input_id: row.try_get("input_id")?,
        profile_id: row.try_get("profile_id")?,
        model: row.try_get("model")?,
        flag: row.try_get("flag")?,
        order: from_json(&row.try_get::<String, _>("order_json")?)?,
        request: row.try_get("request")?,
        response: row.try_get("response")?,
        preferred_trial_id: row.try_get("preferred_trial_id")?,
        tie: row.try_get("tie")?,
        reason: row.try_get("reason")?,
        status: row.try_get("status")?,
        error: row.try_get("error")?,
        trace_id: row.try_get("trace_id")?,
        created_at: row.try_get("created_at")?,
    })
}
