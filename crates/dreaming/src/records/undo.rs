use chrono::Utc;
use serde_json::Value;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

use rushdino_common::{AppError, Result};

use crate::checks;

use super::{
    map_change,
    store::{change_in, record_in},
    to_json, DerivedRecord, DreamChange, CHANGE_COLUMNS, PIN_OPERATIONS, UNDO_REASONS,
};

/// Returns the pin of applied `pin_*` change `change` to what it was before it.
async fn undo_pin(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<()> {
    use rushdino_agent::pinned_instructions::{self as pins, PinSnapshot};
    let undo = &change.detail["undo"];
    let before: Vec<PinSnapshot> = serde_json::from_value(undo["pins"].clone())
        .map_err(|_| AppError::Conflict("this change keeps nothing to undo".to_owned()))?;
    for pin in &before {
        let version = undo["versions"][pin.id.as_str()]
            .as_str()
            .unwrap_or_default();
        pins::restore_in(tx, pin, version).await?;
    }
    Ok(())
}

/// Undoes applied change `id` for `reason`: its records return to what they were before it,
/// as new versions, and its claim key waits for new support before it is proposed again.
/// Refuses when a record changed since, so later work is never overwritten.
pub async fn undo(pool: &SqlitePool, id: &str, reason: &str) -> Result<DreamChange> {
    valid_reason(reason)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    undo_in(&mut tx, id, reason).await?;
    let undone = change_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(undone)
}

async fn undo_in(tx: &mut Transaction<'_, Sqlite>, id: &str, reason: &str) -> Result<()> {
    let change = change_in(tx, id).await?;
    if !matches!(change.status.as_str(), "applied" | "approved") {
        return Err(AppError::Conflict(format!(
            "this change is {}, not an applied change",
            change.status
        )));
    }
    if change.undone_at.is_some() {
        return Err(AppError::Conflict(
            "this change is already undone".to_owned(),
        ));
    }
    if change.operation == "near_collision" {
        return Err(AppError::Conflict(
            "a near_collision entry cannot be undone directly; undo its retireChangeId instead"
                .to_owned(),
        ));
    }
    if PIN_OPERATIONS.contains(&change.operation.as_str()) {
        undo_pin(tx, &change).await?;
    } else if change.operation == "attach" {
        detach(
            tx,
            change.record_id.as_deref().unwrap_or_default(),
            &change.evidence,
        )
        .await?;
    } else {
        let undo = &change.detail["undo"];
        for (record, version) in undo["versions"].as_object().into_iter().flatten() {
            let current = record_in(tx, record).await?;
            if version.as_i64() != Some(current.version) {
                return Err(AppError::Conflict(format!(
                    "record {record} changed since this change; undo would overwrite it"
                )));
            }
        }
        for created in undo["created"].as_array().into_iter().flatten() {
            let current = record_in(tx, created.as_str().unwrap_or_default()).await?;
            restore(tx, &current, "rejected", &current, id).await?;
        }
        for before in undo["restore"].as_array().into_iter().flatten() {
            let before = record_from_json(before)?;
            let current = record_in(tx, &before.id).await?;
            restore(tx, &current, &before.status, &before, id).await?;
        }
    }
    sqlx::query("UPDATE dream_changes SET undone_at=?2, reason=?3 WHERE id=?1")
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .bind(reason)
        .execute(&mut **tx)
        .await?;
    if change.operation == "retire" {
        if let Some(collision_id) = change.detail["collisionChangeId"].as_str() {
            sqlx::query(
                "UPDATE dream_changes \
                 SET status = 'logged', decided_at = NULL, decided_by = NULL \
                 WHERE id = ?1 AND operation = 'near_collision' AND status = 'approved' \
                   AND EXISTS (SELECT 1 FROM derived_records WHERE id = dream_changes.record_id AND status IN ('active', 'waiting')) \
                   AND EXISTS (SELECT 1 FROM derived_records WHERE id = json_extract(dream_changes.inputs_json, '$[0]') AND status IN ('active', 'waiting'))",
            )
            .bind(collision_id)
            .execute(&mut **tx)
            .await?;
        }
    }
    crate::sim::update_status_by_change_in(tx, id, "rejected", Some(reason)).await?;
    Ok(())
}

/// SQL subquery selecting the id of the newest applied change that admitted `record_expr`'s current wording.
pub(crate) fn admission_subquery(record_expr: &str) -> String {
    format!(
        "SELECT id FROM dream_changes \
         WHERE (record_id={record_expr} OR EXISTS (SELECT 1 FROM json_each(json_extract(detail_json,'$.parts')) \
           WHERE value={record_expr})) \
         AND operation IN ('add','merge','split','rephrase','return') \
         AND status IN ('applied','approved') AND undone_at IS NULL \
         ORDER BY decided_at DESC, rowid DESC LIMIT 1"
    )
}

/// SQL subquery selecting the id of the newest applied change that admitted `record_expr`, undone or not:
/// what a reverted item was measured under.
pub(crate) fn last_admission_subquery(record_expr: &str) -> String {
    format!(
        "SELECT id FROM dream_changes \
         WHERE (record_id={record_expr} OR EXISTS (SELECT 1 FROM json_each(json_extract(detail_json,'$.parts')) \
           WHERE value={record_expr})) \
         AND operation IN ('add','merge','split','rephrase','return') \
         AND status IN ('applied','approved') \
         ORDER BY decided_at DESC, rowid DESC LIMIT 1"
    )
}

/// The newest applied change that admitted `record_id`'s current wording (its `add`, `merge`,
/// `split`, `rephrase` or `return`, not undone), with when it was decided.
pub(crate) async fn admission(
    pool: &SqlitePool,
    record_id: &str,
) -> Result<Option<(String, chrono::DateTime<Utc>)>> {
    let subquery = admission_subquery("?1");
    let row: Option<(String, Option<String>)> = sqlx::query_as(&format!(
        "SELECT id, decided_at FROM dream_changes WHERE id IS ({subquery})"
    ))
    .bind(record_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|(id, at)| {
        let at = chrono::DateTime::parse_from_rfc3339(at.as_deref()?).ok()?;
        Some((id, at.with_timezone(&Utc)))
    }))
}

/// Reverts Guidance the dream measured as harmful: undoes the change that admitted its current
/// wording as "wrong", keeping `effect` on it. None when nothing admitted it or a record moved
/// on since, so undo would overwrite later work.
pub(crate) async fn revert(
    pool: &SqlitePool,
    record_id: &str,
    effect: &Value,
) -> Result<Option<String>> {
    let Some((change, _)) = admission(pool, record_id).await? else {
        return Ok(None);
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    match undo_in(&mut tx, &change, "wrong").await {
        Ok(()) => {}
        Err(AppError::Conflict(reason)) => {
            tracing::warn!(record = record_id, %reason, "harmful Guidance not reverted");
            return Ok(None);
        }
        Err(error) => return Err(error),
    }
    sqlx::query(
        "UPDATE dream_changes SET detail_json=json_set(detail_json,'$.revertedFor',json(?2)) \
         WHERE id=?1",
    )
    .bind(&change)
    .bind(effect.to_string())
    .execute(&mut *tx)
    .await?;
    crate::sim::update_status_by_change_in(&mut tx, &change, "reverted", Some(&effect.to_string()))
        .await?;
    tx.commit().await?;
    Ok(Some(change))
}

fn record_from_json(value: &Value) -> Result<DerivedRecord> {
    let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
    let list = |name: &str| -> Vec<String> {
        value[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    if value["id"].as_str().is_none() {
        return Err(AppError::Conflict(
            "this change keeps nothing to undo".to_owned(),
        ));
    }
    Ok(DerivedRecord {
        id: field("id"),
        kind: field("kind"),
        subject: field("subject"),
        attribute: field("attribute"),
        claim_scope: field("claimScope"),
        memory_scope: value["memoryScope"]
            .as_str()
            .filter(|scope| !scope.is_empty())
            .unwrap_or(rushdino_agent::memory_scope::GENERAL)
            .to_owned(),
        polarity: field("polarity"),
        conditions: field("conditions"),
        target: value["target"].as_str().map(str::to_owned),
        issue: value["issue"].as_str().map(str::to_owned),
        tier: field("tier"),
        text: field("text"),
        qualifiers: list("qualifiers"),
        evidence: list("evidence"),
        status: field("status"),
        version: value["version"].as_i64().unwrap_or_default(),
        created_at: field("createdAt"),
        updated_at: field("updatedAt"),
    })
}

/// Writes `current`'s next version with `before`'s text, tier, qualifiers and evidence.
async fn restore(
    tx: &mut Transaction<'_, Sqlite>,
    current: &DerivedRecord,
    status: &str,
    before: &DerivedRecord,
    change_id: &str,
) -> Result<()> {
    let version = current.version + 1;
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE derived_records SET status=?2, text=?3, tier=?4, qualifiers_json=?5, \
         evidence_json=?6, version=?7, updated_at=?8 WHERE id=?1 AND version=?9",
    )
    .bind(&current.id)
    .bind(status)
    .bind(&before.text)
    .bind(&before.tier)
    .bind(to_json(&before.qualifiers))
    .bind(to_json(&before.evidence))
    .bind(version)
    .bind(&now)
    .bind(current.version)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO derived_record_versions \
         (record_id,version,text,qualifiers_json,evidence_json,change_id,created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )
    .bind(&current.id)
    .bind(version)
    .bind(&before.text)
    .bind(to_json(&before.qualifiers))
    .bind(to_json(&before.evidence))
    .bind(change_id)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    rushdino_context::sync_derived_record_by_id_in(tx, &current.id, None).await?;
    Ok(())
}

/// Removes `evidence` an attach added.
async fn detach(
    tx: &mut Transaction<'_, Sqlite>,
    record_id: &str,
    evidence: &[String],
) -> Result<()> {
    let record = record_in(tx, record_id).await?;
    let kept: Vec<String> = record
        .evidence
        .into_iter()
        .filter(|id| !evidence.contains(id))
        .collect();
    sqlx::query("UPDATE derived_records SET evidence_json=?2, updated_at=?3 WHERE id=?1")
        .bind(record_id)
        .bind(to_json(&kept))
        .bind(Utc::now().to_rfc3339())
        .execute(&mut **tx)
        .await?;
    rushdino_context::sync_derived_record_by_id_in(tx, record_id, None).await?;
    Ok(())
}

fn valid_reason(reason: &str) -> Result<()> {
    if UNDO_REASONS.contains(&reason) {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "an undo reason is one of {}",
            UNDO_REASONS.join(", ")
        )))
    }
}

/// `attribute` as the claim attribute registry names it, when the registry knows it or an
/// alias of it; an unknown attribute stays as given.
pub(crate) async fn canonical_attribute(pool: &SqlitePool, attribute: &str) -> Result<String> {
    Ok(
        rushdino_agent::pinned_instructions::registered_attribute(pool, attribute)
            .await?
            .unwrap_or_else(|| attribute.to_owned()),
    )
}

/// The newest undo, rejection or expiry of a change that wrote the claim key (subject,
/// attribute, claim scope): its change id and when it was decided. None once a later change
/// of the key applied or was approved and stands.
pub(crate) async fn rejection_of(
    pool: &SqlitePool,
    subject: &str,
    attribute: &str,
    claim_scope: &str,
) -> Result<Option<(String, chrono::DateTime<Utc>)>> {
    let rows = sqlx::query(
        "SELECT c.id, COALESCE(c.undone_at, c.decided_at) AS at, r.subject, r.attribute, \
         r.claim_scope, c.status, c.undone_at \
         FROM dream_changes c JOIN derived_records r ON r.id=c.record_id \
         WHERE c.operation IN ('add','merge','split','rephrase') \
         AND c.status IN ('rejected','applied','approved')",
    )
    .fetch_all(pool)
    .await?;
    let key = |subject: &str, attribute: &str, claim_scope: &str| {
        [subject, attribute, claim_scope].map(checks::normalize)
    };
    let wanted = key(
        subject,
        &canonical_attribute(pool, attribute).await?,
        claim_scope,
    );
    let mut newest: Option<(String, chrono::DateTime<Utc>)> = None;
    let mut standing: Option<chrono::DateTime<Utc>> = None;
    for row in rows {
        let recorded = canonical_attribute(pool, &row.try_get::<String, _>("attribute")?).await?;
        let found = key(
            &row.try_get::<String, _>("subject")?,
            &recorded,
            &row.try_get::<String, _>("claim_scope")?,
        );
        let Some(at) = row
            .try_get::<Option<String>, _>("at")?
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok())
            .map(|at| at.with_timezone(&Utc))
        else {
            continue;
        };
        if found != wanted {
            continue;
        }
        let turned_down = row.try_get::<String, _>("status")? == "rejected"
            || row.try_get::<Option<String>, _>("undone_at")?.is_some();
        if !turned_down {
            standing = standing.max(Some(at));
        } else if newest.as_ref().is_none_or(|(_, newer)| at > *newer) {
            newest = Some((row.try_get("id")?, at));
        }
    }
    Ok(newest.filter(|(_, at)| standing.is_none_or(|standing| standing < *at)))
}

/// The newest undo, rejection or expiry of a `retire`, `return`, `merge` or `split` of exactly
/// `records` (or `delete` of one) in `scope`: its change id and when it was decided. A retire
/// and a delete of one item take it out alike, so turning down one blocks both, and so do
/// `pin_retire` and `pin_delete`.
pub(crate) async fn turned_down_edit(
    pool: &SqlitePool,
    operation: &str,
    records: &[String],
) -> Result<Option<(String, chrono::DateTime<Utc>)>> {
    let family = match operation {
        "retire" | "delete" => "?1,'retire','delete'",
        "pin_retire" | "pin_delete" => "?1,'pin_retire','pin_delete'",
        _ => "?1",
    };
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE operation IN ({family}) \
         AND (status='rejected' OR undone_at IS NOT NULL)"
    ))
    .bind(operation)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_change)
    .collect::<Result<_>>()?;
    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids.dedup();
        ids
    };
    let wanted = sorted(records.to_vec());
    let mut newest: Option<(String, chrono::DateTime<Utc>)> = None;
    for change in changes {
        let edited = if matches!(operation, "retire" | "return" | "delete") {
            change.record_id.into_iter().collect()
        } else {
            change.inputs
        };
        let Some(at) = change
            .undone_at
            .or(change.decided_at)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok())
            .map(|at| at.with_timezone(&Utc))
        else {
            continue;
        };
        if sorted(edited) == wanted && newest.as_ref().is_none_or(|(_, newer)| at > *newer) {
            newest = Some((change.id, at));
        }
    }
    Ok(newest)
}

/// Observations cited by operations dropped because rejection `change_id` blocked them.
pub(crate) async fn blocked_evidence(pool: &SqlitePool, change_id: &str) -> Result<Vec<String>> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT evidence_json FROM dream_changes WHERE status='dropped' \
         AND json_extract(detail_json,'$.blockedBy')=?1",
    )
    .bind(change_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .flat_map(|raw| serde_json::from_str::<Vec<String>>(raw).unwrap_or_default())
        .collect())
}
