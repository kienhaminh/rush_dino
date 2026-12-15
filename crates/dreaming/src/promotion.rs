//! Durable, operator-reviewed proposals to move Space Memory into Knowledge.
use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::Serialize;
use sqlx::{FromRow, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use super::records::DerivedRecord;

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Promotion {
    pub id: String,
    pub dream_id: String,
    pub record_id: String,
    pub base_version: i64,
    pub space_id: String,
    pub text: String,
    pub evidence_json: String,
    pub status: String,
    pub page_id: Option<String>,
    pub revision_id: Option<String>,
    pub reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Called inside the Dreaming checkpoint transaction, so replay cannot duplicate proposals.
pub(crate) async fn insert_proposal(
    tx: &mut Transaction<'_, Sqlite>,
    dream_id: &str,
    record: &DerivedRecord,
) -> Result<()> {
    let Some(space) = record
        .memory_scope
        .strip_prefix("project:")
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let evidence =
        serde_json::to_string(&record.evidence).map_err(|e| AppError::Agent(e.to_string()))?;
    let now = Utc::now().to_rfc3339();
    sqlx::query("INSERT OR IGNORE INTO context_promotions (id,dream_id,record_id,base_version,space_id,text,evidence_json,status,created_at,updated_at) SELECT ?1,?2,r.id,r.version,?3,r.text,r.evidence_json,'pending',?4,?4 FROM derived_records r JOIN spaces s ON s.id=?3 WHERE r.id=?5 AND r.kind='memory' AND r.status='active' AND r.version=?6 AND r.memory_scope=?7 AND r.text=?8 AND r.evidence_json=?9 AND json_array_length(r.evidence_json)>0 AND NOT EXISTS (SELECT 1 FROM context_promotions p WHERE p.record_id=r.id AND p.status IN ('rejected','undone') AND p.text=r.text AND p.evidence_json=r.evidence_json) AND NOT EXISTS (SELECT 1 FROM json_each(r.evidence_json) e WHERE NOT EXISTS (SELECT 1 FROM shareable_observations o WHERE o.id=e.value))")
        .bind(Uuid::new_v4().to_string()).bind(dream_id).bind(space).bind(now).bind(&record.id).bind(record.version).bind(&record.memory_scope).bind(&record.text).bind(evidence).execute(&mut **tx).await?;
    Ok(())
}

pub async fn list(pool: &SqlitePool) -> Result<Vec<Promotion>> {
    Ok(sqlx::query_as::<_, Promotion>(
        "SELECT * FROM context_promotions ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn get(pool: &SqlitePool, id: &str) -> Result<Promotion> {
    sqlx::query_as::<_, Promotion>("SELECT * FROM context_promotions WHERE id=?1")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("promotion {id}")))
}

pub async fn reject(pool: &SqlitePool, id: &str, reason: &str) -> Result<Promotion> {
    if reason.trim().is_empty() {
        return Err(AppError::Validation("rejection requires a reason".into()));
    }
    let updated = sqlx::query("UPDATE context_promotions SET status='rejected',reason=?2,updated_at=?3 WHERE id=?1 AND status='pending'")
        .bind(id).bind(reason.trim()).bind(Utc::now().to_rfc3339()).execute(pool).await?;
    let item = get(pool, id).await?;
    if updated.rows_affected() == 0 && item.status != "rejected" {
        return Err(AppError::Conflict("promotion is no longer pending".into()));
    }
    Ok(item)
}

/// Check before staging a page; finalization checks again under the write transaction.
pub async fn ensure_pending(pool: &SqlitePool, id: &str) -> Result<Promotion> {
    let item = get(pool, id).await?;
    if item.status == "applied" {
        return Ok(item);
    }
    if item.status != "pending" {
        return Err(AppError::Conflict("promotion is no longer pending".into()));
    }
    let valid: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM derived_records WHERE id=?1 AND kind='memory' AND status='active' AND version=?2 AND memory_scope=?3 AND text=?4 AND evidence_json=?5)")
        .bind(&item.record_id).bind(item.base_version).bind(format!("project:{}",item.space_id)).bind(&item.text).bind(&item.evidence_json).fetch_one(pool).await?;
    if valid == 0 {
        return Err(AppError::Conflict("Memory changed since proposal".into()));
    }
    Ok(item)
}

/// Retire only after the exact Space-scoped immutable page revision is durable.
pub async fn finalize(
    pool: &SqlitePool,
    id: &str,
    path: &str,
    revision: &str,
) -> Result<Promotion> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let item = sqlx::query_as::<_, Promotion>("SELECT * FROM context_promotions WHERE id=?1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("promotion {id}")))?;
    if item.status == "applied" {
        if item.page_id.as_deref() != Some(path) || item.revision_id.as_deref() != Some(revision) {
            return Err(AppError::Conflict(
                "promotion already published to another revision".into(),
            ));
        }
        tx.commit().await?;
        return Ok(item);
    }
    if item.status != "pending" {
        return Err(AppError::Conflict("promotion is no longer pending".into()));
    }
    let revision_exists: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_revisions WHERE space_id=?1 AND path=?2 AND revision=?3)")
        .bind(&item.space_id).bind(path).bind(revision).fetch_one(&mut *tx).await?;
    if revision_exists == 0 {
        return Err(AppError::Conflict(
            "Knowledge revision is not durable".into(),
        ));
    }
    let now = Utc::now().to_rfc3339();
    let changed = sqlx::query("UPDATE derived_records SET status='retired',version=version+1,updated_at=?1 WHERE id=?2 AND kind='memory' AND status='active' AND version=?3 AND memory_scope=?4 AND text=?5 AND evidence_json=?6 AND NOT EXISTS (SELECT 1 FROM json_each(derived_records.evidence_json) e WHERE NOT EXISTS (SELECT 1 FROM shareable_observations o WHERE o.id=e.value))")
        .bind(&now).bind(&item.record_id).bind(item.base_version).bind(format!("project:{}",item.space_id)).bind(&item.text).bind(&item.evidence_json).execute(&mut *tx).await?;
    if changed.rows_affected() != 1 {
        return Err(AppError::Conflict("Memory changed since proposal".into()));
    }
    sqlx::query("INSERT INTO derived_record_versions (record_id,version,text,qualifiers_json,evidence_json,change_id,created_at) SELECT id,version,text,qualifiers_json,evidence_json,?1,?2 FROM derived_records WHERE id=?3")
        .bind(id).bind(&now).bind(&item.record_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE context_promotions SET status='applied',page_id=?2,revision_id=?3,updated_at=?4 WHERE id=?1 AND status='pending'")
        .bind(id).bind(path).bind(revision).bind(&now).execute(&mut *tx).await?;
    tx.commit().await?;
    get(pool, id).await
}

/// Undo removes the approval and returns Memory to recall without overwriting page edits.
pub async fn undo(pool: &SqlitePool, id: &str, reason: &str) -> Result<Promotion> {
    if reason.trim().is_empty() {
        return Err(AppError::Validation("undo requires a reason".into()));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let item = sqlx::query_as::<_, Promotion>("SELECT * FROM context_promotions WHERE id=?1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("promotion {id}")))?;
    if item.status == "undone" {
        tx.commit().await?;
        return Ok(item);
    }
    if item.status != "applied" {
        return Err(AppError::Conflict("promotion is not applied".into()));
    }
    let now = Utc::now().to_rfc3339();
    let changed = sqlx::query("UPDATE derived_records SET status='active',version=version+1,updated_at=?1 WHERE id=?2 AND status='retired' AND version=?3 AND memory_scope=?4 AND text=?5 AND evidence_json=?6")
        .bind(&now).bind(&item.record_id).bind(item.base_version+1).bind(format!("project:{}",item.space_id)).bind(&item.text).bind(&item.evidence_json).execute(&mut *tx).await?;
    if changed.rows_affected() != 1 {
        return Err(AppError::Conflict("Memory changed after promotion".into()));
    }
    sqlx::query("INSERT INTO derived_record_versions (record_id,version,text,qualifiers_json,evidence_json,change_id,created_at) SELECT id,version,text,qualifiers_json,evidence_json,?1,?2 FROM derived_records WHERE id=?3")
        .bind(id).bind(&now).bind(&item.record_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE context_promotions SET status='undone',reason=?2,updated_at=?3 WHERE id=?1 AND status='applied'")
        .bind(id).bind(reason.trim()).bind(&now).execute(&mut *tx).await?;
    tx.commit().await?;
    get(pool, id).await
}

/// Index a bounded set of current, independently supported private Space Memories. The index
/// contains references only; the view rechecks scope and source visibility on every read.
pub(super) async fn index_private_pending(pool: &SqlitePool) -> Result<usize> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let ids: Vec<(String, String)> = sqlx::query_as(
        "SELECT e.promotion_id,e.dream_id FROM dream_eligible_internal_knowledge e \
         WHERE NOT EXISTS (SELECT 1 FROM dream_internal_knowledge i WHERE i.promotion_id=e.promotion_id) \
         ORDER BY e.promotion_id LIMIT 20",
    ).fetch_all(&mut *tx).await?;
    let now = Utc::now().to_rfc3339();
    for (id, dream) in &ids {
        sqlx::query("INSERT INTO dream_internal_knowledge(promotion_id,indexed_at) VALUES (?1,?2)")
            .bind(id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json) VALUES (?1,?2,'indexed','Private Space Memory indexed for scoped recall',?3,'{}')")
            .bind(id).bind(dream).bind(&now).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(ids.len())
}

#[cfg(test)]
#[path = "promotion_tests.rs"]
mod tests;
