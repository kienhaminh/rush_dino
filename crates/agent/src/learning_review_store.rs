use std::collections::BTreeMap;

use rushdino_common::{AppError, Result};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::{
    learning_review_sources::sha256,
    learning_reviews::{
        LearningEvidence, LearningFinding, LearningReview, LearningReviewList, LearningScope,
    },
};

pub async fn list_learning_reviews(
    pool: &SqlitePool,
    project_id: Option<&str>,
) -> Result<LearningReviewList> {
    if let Some(project_id) = project_id {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)")
            .bind(project_id)
            .fetch_one(pool)
            .await?;
        if !exists {
            return Err(AppError::NotFound(format!("project {project_id}")));
        }
    }
    let rows = sqlx::query(
        "SELECT id, project_id, created_at, model, analyzed_episodes, skipped_episodes, \
                rejected_findings, findings_json FROM learning_reviews \
         WHERE project_id IS ? ORDER BY created_at DESC, id DESC LIMIT 20",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let items = rows.iter().map(decode_review).collect::<Result<Vec<_>>>()?;
    Ok(LearningReviewList { items })
}

pub(crate) async fn cached_review(
    pool: &SqlitePool,
    project_id: Option<&str>,
    corpus_hash: &str,
    model: Option<&str>,
) -> Result<Option<LearningReview>> {
    let row = sqlx::query(
        "SELECT id, project_id, created_at, model, analyzed_episodes, skipped_episodes, \
                rejected_findings, findings_json FROM learning_reviews \
         WHERE project_id IS ? AND corpus_hash=? AND model IS ? \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(project_id)
    .bind(corpus_hash)
    .bind(model)
    .fetch_optional(pool)
    .await?;
    row.as_ref().map(decode_review).transpose()
}

pub(crate) async fn save_review(
    pool: &SqlitePool,
    review: &LearningReview,
    corpus_hash: &str,
) -> Result<()> {
    let mut tx = pool.begin().await?;
    let created_at = &review.created_at;
    for finding in &review.findings {
        let issue_key = issue_key(finding);
        let new_id = format!("iss_{}", Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO issues (id, project_id, kind, key, occurrences, last_evidence_json, \
                                 first_seen_at, last_seen_at) \
             VALUES (?, ?, 'learning_review', ?, 0, '[]', ?, ?) \
             ON CONFLICT DO NOTHING",
        )
        .bind(&new_id)
        .bind(&review.project_id)
        .bind(&issue_key)
        .bind(created_at)
        .bind(created_at)
        .execute(&mut *tx)
        .await?;
        let issue_id: String = sqlx::query_scalar(
            "SELECT id FROM issues WHERE project_id IS ? AND kind='learning_review' AND key=?",
        )
        .bind(&review.project_id)
        .bind(&issue_key)
        .fetch_one(&mut *tx)
        .await?;

        let mut by_run: BTreeMap<&str, Vec<&LearningEvidence>> = BTreeMap::new();
        for evidence in &finding.evidence {
            by_run.entry(&evidence.run_id).or_default().push(evidence);
        }
        for (run_id, evidence) in by_run {
            let snapshot = serde_json::to_string(&evidence)
                .map_err(|error| AppError::Agent(format!("learning evidence encode: {error}")))?;
            sqlx::query(
                "INSERT OR IGNORE INTO learning_issue_occurrences (issue_id, run_id, evidence_json, created_at) \
                 VALUES (?, ?, ?, ?)",
            )
            .bind(&issue_id)
            .bind(run_id)
            .bind(snapshot)
            .bind(created_at)
            .execute(&mut *tx)
            .await?;
        }
        let last_evidence = serde_json::to_string(&finding.evidence)
            .map_err(|error| AppError::Agent(format!("learning evidence encode: {error}")))?;
        sqlx::query(
            "UPDATE issues SET occurrences=(SELECT COUNT(*) FROM learning_issue_occurrences \
                 WHERE issue_id=?), last_evidence_json=?, last_seen_at=? WHERE id=?",
        )
        .bind(&issue_id)
        .bind(last_evidence)
        .bind(created_at)
        .bind(&issue_id)
        .execute(&mut *tx)
        .await?;
    }
    let findings_json = serde_json::to_string(&review.findings)
        .map_err(|error| AppError::Agent(format!("learning findings encode: {error}")))?;
    sqlx::query(
        "INSERT INTO learning_reviews (id, project_id, created_at, model, analyzed_episodes, \
             skipped_episodes, rejected_findings, corpus_hash, findings_json) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&review.id)
    .bind(&review.project_id)
    .bind(&review.created_at)
    .bind(&review.model)
    .bind(review.analyzed_episodes as i64)
    .bind(review.skipped_episodes as i64)
    .bind(review.rejected_findings as i64)
    .bind(corpus_hash)
    .bind(findings_json)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

fn decode_review(row: &sqlx::sqlite::SqliteRow) -> Result<LearningReview> {
    let findings_json: String = row.try_get("findings_json")?;
    let findings = serde_json::from_str(&findings_json)
        .map_err(|error| AppError::Agent(format!("learning review decode: {error}")))?;
    Ok(LearningReview {
        id: row.try_get("id")?,
        project_id: row.try_get("project_id")?,
        scope: if row.try_get::<Option<String>, _>("project_id")?.is_some() {
            LearningScope::Project
        } else {
            LearningScope::System
        },
        created_at: row.try_get("created_at")?,
        model: row.try_get("model")?,
        analyzed_episodes: nonnegative(row.try_get("analyzed_episodes")?),
        skipped_episodes: nonnegative(row.try_get("skipped_episodes")?),
        rejected_findings: nonnegative(row.try_get("rejected_findings")?),
        findings,
    })
}

fn nonnegative(value: i64) -> usize {
    usize::try_from(value).unwrap_or_default()
}

fn issue_key(finding: &LearningFinding) -> String {
    let normalized = finding
        .title
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|character| character.is_alphanumeric())
        .collect::<String>();
    format!(
        "{}:{:?}:{}:{}",
        finding.category.as_str(),
        finding.target,
        finding.target_name.as_deref().unwrap_or(""),
        sha256(&normalized)
    )
}
