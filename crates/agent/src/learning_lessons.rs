use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::learning_reviews::{LearningFinding, LearningTarget};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningLesson {
    pub id: String,
    pub review_id: String,
    pub finding_id: String,
    pub target: LearningTarget,
    pub target_name: Option<String>,
    pub instruction: String,
    pub active: bool,
    pub created_at: String,
    pub revoked_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApproveLesson {
    pub review_id: String,
    pub finding_id: String,
    pub instruction: String,
}

pub async fn list(pool: &SqlitePool) -> Result<Vec<LearningLesson>> {
    let rows = sqlx::query(
        "SELECT * FROM learning_lessons ORDER BY active DESC, created_at DESC, id DESC LIMIT 100",
    )
    .fetch_all(pool)
    .await?;
    rows.iter().map(decode).collect()
}

pub async fn approve(pool: &SqlitePool, request: ApproveLesson) -> Result<LearningLesson> {
    let instruction = request.instruction.trim();
    if instruction.is_empty() || instruction.chars().count() > 1600 {
        return Err(AppError::Validation(
            "lesson must contain 1–1600 characters".into(),
        ));
    }
    let row = sqlx::query("SELECT project_id, findings_json FROM learning_reviews WHERE id=?")
        .bind(&request.review_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("learning review".into()))?;
    if row.try_get::<Option<String>, _>("project_id")?.is_some() {
        return Err(AppError::Validation(
            "shared lessons require a system review".into(),
        ));
    }
    let findings: Vec<LearningFinding> =
        serde_json::from_str(&row.try_get::<String, _>("findings_json")?)
            .map_err(|error| AppError::Agent(error.to_string()))?;
    let finding = findings
        .into_iter()
        .find(|f| f.id == request.finding_id)
        .ok_or_else(|| AppError::NotFound("learning finding".into()))?;
    if !finding.eligible
        || matches!(
            finding.target,
            LearningTarget::Runtime | LearningTarget::General
        )
    {
        return Err(AppError::Validation(
            "lesson requires recurring evidence and an actionable guidance target".into(),
        ));
    }
    let lesson = LearningLesson {
        id: format!("ll_{}", Uuid::new_v4().simple()),
        review_id: request.review_id,
        finding_id: request.finding_id,
        target: finding.target,
        target_name: finding.target_name,
        instruction: instruction.to_owned(),
        active: true,
        created_at: Utc::now().to_rfc3339(),
        revoked_at: None,
    };
    let target =
        serde_json::to_value(lesson.target).map_err(|error| AppError::Agent(error.to_string()))?;
    let result = sqlx::query("INSERT INTO learning_lessons (id,review_id,finding_id,target,target_name,instruction,created_at) VALUES (?,?,?,?,?,?,?)")
        .bind(&lesson.id).bind(&lesson.review_id).bind(&lesson.finding_id)
        .bind(target.as_str().unwrap_or_default()).bind(&lesson.target_name)
        .bind(&lesson.instruction).bind(&lesson.created_at).execute(pool).await;
    match result {
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() || error.message().contains("learning lesson budget") => {
            Err(AppError::Conflict("lesson already active or shared guidance budget reached (12 lessons / 6000 characters)".into()))
        }
        Err(error) => Err(error.into()),
        Ok(_) => Ok(lesson),
    }
}

pub async fn revoke(pool: &SqlitePool, id: &str) -> Result<LearningLesson> {
    let row = sqlx::query("UPDATE learning_lessons SET active=0, revoked_at=COALESCE(revoked_at,?) WHERE id=? RETURNING *")
        .bind(Utc::now().to_rfc3339()).bind(id).fetch_optional(pool).await?
        .ok_or_else(|| AppError::NotFound("learning lesson".into()))?;
    decode(&row)
}

fn decode(row: &sqlx::sqlite::SqliteRow) -> Result<LearningLesson> {
    let target: String = row.try_get("target")?;
    Ok(LearningLesson {
        id: row.try_get("id")?,
        review_id: row.try_get("review_id")?,
        finding_id: row.try_get("finding_id")?,
        target: serde_json::from_value(serde_json::Value::String(target))
            .map_err(|error| AppError::Agent(error.to_string()))?,
        target_name: row.try_get("target_name")?,
        instruction: row.try_get("instruction")?,
        active: row.try_get("active")?,
        created_at: row.try_get("created_at")?,
        revoked_at: row.try_get("revoked_at")?,
    })
}
