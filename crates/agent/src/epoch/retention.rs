use chrono::{DateTime, Duration, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionReport {
    pub retention_days: u32,
    pub epochs_eligible: i64,
    pub history_entries_eligible: i64,
    pub epochs_deleted: u64,
    pub history_entries_deleted: u64,
    pub status: RetentionStatus,
    pub last_cleanup: Option<CleanupSummary>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionStatus {
    pub total_epochs: i64,
    pub protected_epochs: i64,
    pub eligible_epochs: i64,
    pub total_history_entries: i64,
    pub eligible_history_entries: i64,
    pub snapshot_bytes: i64,
    pub eligible_snapshot_bytes: i64,
    pub checked_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupSummary {
    pub completed_at: String,
    pub retention_days: u32,
    pub epochs_deleted: u64,
    pub history_entries_deleted: u64,
    pub snapshot_bytes_deleted: i64,
}

const CANDIDATES: &str = r#"
WITH protected(epoch_id) AS (
    SELECT epoch_id FROM conversation_epochs
    UNION SELECT epoch_id FROM workflow_run_epochs
    UNION SELECT epoch_id FROM command_tasks WHERE epoch_id IS NOT NULL
    UNION SELECT epoch_id FROM variants
    UNION SELECT epoch_id FROM trace_spans WHERE epoch_id IS NOT NULL
    UNION SELECT j.value FROM learning_reviews r, json_tree(r.findings_json) j
      WHERE j.key = 'epochId' AND j.type = 'text'
    UNION SELECT j.value FROM learning_issue_occurrences o, json_tree(o.evidence_json) j
      WHERE j.key = 'epochId' AND j.type = 'text'
    UNION SELECT j.value FROM issues i, json_tree(i.last_evidence_json) j
      WHERE j.key = 'epochId' AND j.type = 'text'
), expired_history AS (
    SELECT h.rowid AS id FROM conversation_epoch_history h
    WHERE ?2 > 0 AND julianday(h.bound_at) < julianday(?1)
      AND NOT EXISTS (SELECT 1 FROM protected p WHERE p.epoch_id = h.epoch_id)
), protected_epochs AS (
    SELECT e.id FROM prompt_epochs e
    WHERE EXISTS (SELECT 1 FROM protected p WHERE p.epoch_id = e.id)
       OR EXISTS (SELECT 1 FROM conversation_epoch_history h WHERE h.epoch_id = e.id
           AND h.rowid NOT IN (SELECT id FROM expired_history))
), expired_epochs AS (
    SELECT e.id FROM prompt_epochs e
    WHERE ?2 > 0
      AND julianday(COALESCE(NULLIF(e.last_used_at, ''), e.created_at)) < julianday(?1)
      AND NOT EXISTS (SELECT 1 FROM protected_epochs p WHERE p.id = e.id)
), epoch_sizes AS (
    SELECT id, length(CAST(layers_json AS BLOB)) + length(CAST(agents_json AS BLOB))
        + length(CAST(tool_digest AS BLOB)) AS bytes FROM prompt_epochs
)

"#;

pub async fn run(
    pool: &SqlitePool,
    retention_days: u32,
    now: DateTime<Utc>,
    preview: bool,
) -> Result<RetentionReport> {
    let mut report = RetentionReport {
        retention_days,
        ..Default::default()
    };
    let cutoff = (now - Duration::days(i64::from(retention_days))).to_rfc3339();
    let mut tx = if preview || retention_days == 0 {
        pool.begin().await?
    } else {
        pool.begin_with("BEGIN IMMEDIATE").await?
    };
    report.status = status(&mut tx, retention_days, &cutoff).await?;
    report.history_entries_eligible = report.status.eligible_history_entries;
    report.epochs_eligible = report.status.eligible_epochs;
    if !preview && retention_days > 0 {
        report.history_entries_deleted = sqlx::query(&format!(
            "{CANDIDATES}
            DELETE FROM conversation_epoch_history WHERE rowid IN (SELECT id FROM expired_history)"
        ))
        .bind(&cutoff)
        .bind(retention_days)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        report.epochs_deleted = sqlx::query(&format!(
            "{CANDIDATES}
            DELETE FROM prompt_epochs WHERE id IN (SELECT id FROM expired_epochs)"
        ))
        .bind(&cutoff)
        .bind(retention_days)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let summary = CleanupSummary {
            completed_at: Utc::now().to_rfc3339(),
            retention_days,
            epochs_deleted: report.epochs_deleted,
            history_entries_deleted: report.history_entries_deleted,
            snapshot_bytes_deleted: report.status.eligible_snapshot_bytes,
        };
        let json = serde_json::to_string(&summary)
            .map_err(|error| AppError::Agent(format!("encode epoch cleanup: {error}")))?;
        sqlx::query(
            "INSERT INTO epoch_retention_state (id, last_cleanup_json) VALUES (1, ?1)
            ON CONFLICT(id) DO UPDATE SET last_cleanup_json = excluded.last_cleanup_json",
        )
        .bind(json)
        .execute(&mut *tx)
        .await?;
        report.last_cleanup = Some(summary);
        report.status = status(&mut tx, retention_days, &cutoff).await?;
    } else {
        let saved: Option<String> =
            sqlx::query_scalar("SELECT last_cleanup_json FROM epoch_retention_state WHERE id = 1")
                .fetch_optional(&mut *tx)
                .await?;
        report.last_cleanup = saved
            .map(|json| {
                serde_json::from_str(&json)
                    .map_err(|error| AppError::Agent(format!("decode epoch cleanup: {error}")))
            })
            .transpose()?;
    }
    tx.commit().await?;
    Ok(report)
}

async fn status(
    tx: &mut Transaction<'_, Sqlite>,
    retention_days: u32,
    cutoff: &str,
) -> Result<RetentionStatus> {
    let row = sqlx::query(&format!(
        "{CANDIDATES}
        SELECT (SELECT COUNT(*) FROM prompt_epochs) AS total_epochs,
               (SELECT COUNT(*) FROM protected_epochs) AS protected_epochs,
               (SELECT COUNT(*) FROM expired_epochs) AS eligible_epochs,
               (SELECT COUNT(*) FROM conversation_epoch_history) AS total_history,
               (SELECT COUNT(*) FROM expired_history) AS eligible_history,
               (SELECT COALESCE(SUM(bytes), 0) FROM epoch_sizes) AS snapshot_bytes,
               (SELECT COALESCE(SUM(s.bytes), 0) FROM epoch_sizes s
                 JOIN expired_epochs e ON e.id = s.id) AS eligible_bytes"
    ))
    .bind(cutoff)
    .bind(retention_days)
    .fetch_one(&mut **tx)
    .await?;
    Ok(RetentionStatus {
        total_epochs: row.get("total_epochs"),
        protected_epochs: row.get("protected_epochs"),
        eligible_epochs: row.get("eligible_epochs"),
        total_history_entries: row.get("total_history"),
        eligible_history_entries: row.get("eligible_history"),
        snapshot_bytes: row.get("snapshot_bytes"),
        eligible_snapshot_bytes: row.get("eligible_bytes"),
        checked_at: Utc::now().to_rfc3339(),
    })
}
