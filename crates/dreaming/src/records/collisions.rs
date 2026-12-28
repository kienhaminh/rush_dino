//! Operator resolution of unresolved `near_collision` entries logged by Dreaming.
//!
//! Uses only existing `dream_changes`, `derived_records`, and `derived_record_versions` tables
//! so every retirement is versioned and undoable through `records::undo`.

use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Row, SqlitePool};

use super::{
    apply::insert_applied,
    store::{change_in, record_in},
    DerivedRecord, DreamChange,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollisionResolution {
    KeepBoth,
    KeepNew,
    KeepExisting,
}

impl CollisionResolution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KeepBoth => "keep_both",
            Self::KeepNew => "keep_new",
            Self::KeepExisting => "keep_existing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollisionRecordView {
    pub id: String,
    pub kind: String,
    pub subject: String,
    pub attribute: String,
    pub claim_scope: String,
    pub text: String,
    pub status: String,
    pub created_at: String,
}

impl From<DerivedRecord> for CollisionRecordView {
    fn from(r: DerivedRecord) -> Self {
        Self {
            id: r.id,
            kind: r.kind,
            subject: r.subject,
            attribute: r.attribute,
            claim_scope: r.claim_scope,
            text: r.text,
            status: r.status,
            created_at: r.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NearCollision {
    pub change_id: String,
    pub dream_id: String,
    pub created_at: String,
    pub differs: Vec<String>,
    pub new_record: CollisionRecordView,
    pub existing_record: CollisionRecordView,
}

fn is_live_status(status: &str) -> bool {
    matches!(status, "active" | "waiting")
}

/// Lists unresolved `near_collision` entries where both conflicting records are still
/// `active` or `waiting`, using a single SQL join.
pub async fn list_collisions(pool: &SqlitePool) -> Result<Vec<NearCollision>> {
    let rows = sqlx::query(
        "SELECT c.id AS change_id, c.dream_id, c.detail_json, c.created_at, \
                nr.id AS new_id, nr.kind AS new_kind, nr.subject AS new_subject, \
                nr.attribute AS new_attribute, nr.claim_scope AS new_claim_scope, \
                nr.text AS new_text, nr.status AS new_status, nr.created_at AS new_created_at, \
                er.id AS ex_id, er.kind AS ex_kind, er.subject AS ex_subject, \
                er.attribute AS ex_attribute, er.claim_scope AS ex_claim_scope, \
                er.text AS ex_text, er.status AS ex_status, er.created_at AS ex_created_at \
         FROM dream_changes c \
         JOIN derived_records nr ON nr.id = c.record_id \
         JOIN derived_records er ON er.id = json_extract(c.inputs_json, '$[0]') \
         WHERE c.operation = 'near_collision' \
           AND c.status = 'logged' \
           AND nr.status IN ('active', 'waiting') \
           AND er.status IN ('active', 'waiting') \
         ORDER BY c.created_at DESC \
         LIMIT 100",
    )
    .fetch_all(pool)
    .await?;

    let mut collisions = Vec::with_capacity(rows.len());
    for row in rows {
        let detail_raw: String = row.try_get("detail_json")?;
        let detail: serde_json::Value = serde_json::from_str(&detail_raw).unwrap_or_default();
        let differs: Vec<String> = detail
            .get("differs")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        collisions.push(NearCollision {
            change_id: row.try_get("change_id")?,
            dream_id: row.try_get("dream_id")?,
            created_at: row.try_get("created_at")?,
            differs,
            new_record: CollisionRecordView {
                id: row.try_get("new_id")?,
                kind: row.try_get("new_kind")?,
                subject: row.try_get("new_subject")?,
                attribute: row.try_get("new_attribute")?,
                claim_scope: row.try_get("new_claim_scope")?,
                text: row.try_get("new_text")?,
                status: row.try_get("new_status")?,
                created_at: row.try_get("new_created_at")?,
            },
            existing_record: CollisionRecordView {
                id: row.try_get("ex_id")?,
                kind: row.try_get("ex_kind")?,
                subject: row.try_get("ex_subject")?,
                attribute: row.try_get("ex_attribute")?,
                claim_scope: row.try_get("ex_claim_scope")?,
                text: row.try_get("ex_text")?,
                status: row.try_get("ex_status")?,
                created_at: row.try_get("ex_created_at")?,
            },
        });
    }
    Ok(collisions)
}

/// Resolves an unresolved `near_collision` change atomically. `KeepNew` and `KeepExisting`
/// retire the displaced record via a standard versioned, undoable `dream_changes` `retire` entry.
pub async fn resolve_collision(
    pool: &SqlitePool,
    change_id: &str,
    resolution: CollisionResolution,
    reason: Option<&str>,
) -> Result<DreamChange> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let change = change_in(&mut tx, change_id).await?;
    if change.operation != "near_collision" {
        return Err(AppError::Validation(format!(
            "change {change_id} is not a near_collision entry"
        )));
    }
    if change.status != "logged" {
        return Err(AppError::Conflict(
            "this collision is already resolved".to_owned(),
        ));
    }
    let new_id = change
        .record_id
        .clone()
        .ok_or_else(|| AppError::Conflict("collision entry is missing new record id".to_owned()))?;
    let existing_id = change.inputs.first().cloned().ok_or_else(|| {
        AppError::Conflict("collision entry is missing existing record id".to_owned())
    })?;

    let trimmed_reason = reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut detail = change.detail.clone();
    if !detail.is_object() {
        detail = json!({});
    }
    detail["resolution"] = json!(resolution.as_str());

    let new_rec = record_in(&mut tx, &new_id).await?;
    let existing_rec = record_in(&mut tx, &existing_id).await?;
    if !is_live_status(&new_rec.status) {
        return Err(AppError::Conflict(format!(
            "record {} is already {}",
            new_rec.id, new_rec.status
        )));
    }
    if !is_live_status(&existing_rec.status) {
        return Err(AppError::Conflict(format!(
            "record {} is already {}",
            existing_rec.id, existing_rec.status
        )));
    }

    let victim = match resolution {
        CollisionResolution::KeepBoth => None,
        CollisionResolution::KeepNew => Some(existing_rec),
        CollisionResolution::KeepExisting => Some(new_rec),
    };

    let now = Utc::now().to_rfc3339();
    if let Some(victim) = victim {
        let mut retire = DreamChange::new(&change.dream_id, "retire", "applied");
        retire.record_id = Some(victim.id.clone());
        retire.base_version = Some(victim.version);
        retire.text = Some(victim.text.clone());
        retire.gate = Some("approval".to_owned());
        retire.reason = Some(
            trimmed_reason
                .clone()
                .unwrap_or_else(|| format!("resolved near_collision ({})", resolution.as_str())),
        );
        retire.detail = json!({
            "collisionChangeId": change_id,
            "resolution": resolution.as_str(),
        });
        let retire_id = retire.id.clone();
        insert_applied(&mut tx, &retire).await?;
        sqlx::query("UPDATE dream_changes SET decided_by = 'operator' WHERE id = ?1")
            .bind(&retire_id)
            .execute(&mut *tx)
            .await?;
        if victim.status == "waiting" {
            sqlx::query(
                "UPDATE dream_changes \
                 SET status = 'dropped', reason = 'superseded by collision resolution', decided_at = ?2 \
                 WHERE record_id = ?1 AND operation = 'add' AND status = 'waiting'",
            )
            .bind(&victim.id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        detail["retireChangeId"] = json!(retire_id);
    }

    sqlx::query(
        "UPDATE dream_changes \
         SET status = 'approved', decided_at = ?2, decided_by = 'operator', \
             reason = COALESCE(?3, reason), detail_json = ?4 \
         WHERE id = ?1 AND operation = 'near_collision' AND status = 'logged'",
    )
    .bind(change_id)
    .bind(&now)
    .bind(trimmed_reason.as_deref())
    .bind(detail.to_string())
    .execute(&mut *tx)
    .await?;

    let updated = change_in(&mut tx, change_id).await?;
    tx.commit().await?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::{
        store::{insert_change, insert_record},
        undo,
    };

    async fn seed_collision() -> (SqlitePool, String, String, String) {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO dream_runs(id, trigger, status, started_at) VALUES ('d1', 'manual', 'running', ?1)",
        )
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        let make_rec = |id: &str, text: &str, status: &str| DerivedRecord {
            id: id.to_owned(),
            kind: "memory".to_owned(),
            subject: "user".to_owned(),
            attribute: "response tone".to_owned(),
            claim_scope: "global".to_owned(),
            memory_scope: "general".to_owned(),
            polarity: "positive".to_owned(),
            conditions: String::new(),
            issue: None,
            target: None,
            tier: "short_term".to_owned(),
            qualifiers: vec![],
            text: text.to_owned(),
            evidence: vec![],
            status: status.to_owned(),
            version: 1,
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let mut tx = pool.begin().await.unwrap();
        insert_record(&mut tx, &make_rec("rec-old", "Be concise.", "active"))
            .await
            .unwrap();
        insert_record(&mut tx, &make_rec("rec-new", "Be very detailed.", "active"))
            .await
            .unwrap();
        let mut logged = DreamChange::new("d1", "near_collision", "logged");
        logged.id = "col-1".to_owned();
        logged.record_id = Some("rec-new".to_owned());
        logged.inputs = vec!["rec-old".to_owned()];
        logged.detail = json!({ "differs": ["polarity"] });
        insert_change(&mut tx, &logged).await.unwrap();
        tx.commit().await.unwrap();
        (
            pool,
            "col-1".to_owned(),
            "rec-old".to_owned(),
            "rec-new".to_owned(),
        )
    }

    #[tokio::test]
    async fn keep_both_resolves_without_retiring_either_record() {
        let (pool, col_id, old_id, new_id) = seed_collision().await;
        let listed = list_collisions(&pool).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].differs, vec!["polarity".to_owned()]);

        resolve_collision(
            &pool,
            &col_id,
            CollisionResolution::KeepBoth,
            Some("both valid"),
        )
        .await
        .unwrap();
        assert!(list_collisions(&pool).await.unwrap().is_empty());

        let old_status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
                .bind(&old_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        let new_status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
                .bind(&new_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(old_status, "active");
        assert_eq!(new_status, "active");

        // Double resolve must return Conflict.
        let err = resolve_collision(&pool, &col_id, CollisionResolution::KeepNew, None)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));

        // Direct undo on a resolved near_collision must return Conflict (no fake undo).
        let undo_err = undo(&pool, &col_id, "wrong").await.unwrap_err();
        assert!(matches!(undo_err, AppError::Conflict(_)));
    }

    #[tokio::test]
    async fn resolve_collision_rejects_when_kept_record_is_not_live() {
        let (pool, col_id, old_id, new_id) = seed_collision().await;
        sqlx::query("UPDATE derived_records SET status = 'retired' WHERE id = ?1")
            .bind(&new_id)
            .execute(&pool)
            .await
            .unwrap();
        let err = resolve_collision(&pool, &col_id, CollisionResolution::KeepNew, None)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
        let old_status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
                .bind(&old_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(old_status, "active");
    }

    #[tokio::test]
    async fn keep_new_and_keep_existing_retire_with_undoable_version_history() {
        let (pool, col_id, old_id, new_id) = seed_collision().await;
        let resolved = resolve_collision(&pool, &col_id, CollisionResolution::KeepNew, None)
            .await
            .unwrap();
        let retire_id = resolved.detail["retireChangeId"]
            .as_str()
            .unwrap()
            .to_owned();

        let old_status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
                .bind(&old_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        let new_status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
                .bind(&new_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(old_status, "retired");
        assert_eq!(new_status, "active");

        let retire_row: (Option<String>, Option<String>) =
            sqlx::query_as("SELECT gate, decided_by FROM dream_changes WHERE id = ?1")
                .bind(&retire_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(retire_row.0.as_deref(), Some("approval"));
        assert_eq!(retire_row.1.as_deref(), Some("operator"));

        // Retired record is fully undoable through the standard `records::undo` and re-opens the collision.
        undo(&pool, &retire_id, "wrong").await.unwrap();
        let restored_status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
                .bind(&old_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(restored_status, "active");
        let reopened = list_collisions(&pool).await.unwrap();
        assert_eq!(reopened.len(), 1);
        assert_eq!(reopened[0].change_id, col_id);

        // Retiring a `waiting` collision victim drops its pending `waiting` `add` row.
        let (pool_w, col_w, _old_w, new_w) = seed_collision().await;
        sqlx::query("UPDATE derived_records SET status = 'waiting' WHERE id = ?1")
            .bind(&new_w)
            .execute(&pool_w)
            .await
            .unwrap();
        let mut waiting_add = DreamChange::new("d1", "add", "waiting");
        waiting_add.id = "add-w".to_owned();
        waiting_add.record_id = Some(new_w.clone());
        let mut tx = pool_w.begin().await.unwrap();
        insert_change(&mut tx, &waiting_add).await.unwrap();
        tx.commit().await.unwrap();
        resolve_collision(&pool_w, &col_w, CollisionResolution::KeepExisting, None)
            .await
            .unwrap();
        let add_status: String =
            sqlx::query_scalar("SELECT status FROM dream_changes WHERE id = 'add-w'")
                .fetch_one(&pool_w)
                .await
                .unwrap();
        assert_eq!(add_status, "dropped");

        // Now verify KeepExisting on a fresh collision.
        let (pool2, col_id2, old_id2, new_id2) = seed_collision().await;
        resolve_collision(&pool2, &col_id2, CollisionResolution::KeepExisting, None)
            .await
            .unwrap();
        let old2: String = sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
            .bind(&old_id2)
            .fetch_one(&pool2)
            .await
            .unwrap();
        let new2: String = sqlx::query_scalar("SELECT status FROM derived_records WHERE id = ?1")
            .bind(&new_id2)
            .fetch_one(&pool2)
            .await
            .unwrap();
        assert_eq!(old2, "active");
        assert_eq!(new2, "retired");
    }
}
