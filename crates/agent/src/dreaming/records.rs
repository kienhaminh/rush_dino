//! Derived records and the journal of dream changes (ADR 0035). In this slice every change
//! that alters what reaches prompts is a proposal the operator approves or rejects; attaching
//! evidence to a record, which leaves its text alone, applies at once. Approval writes against
//! the version the change was proposed on, so a record that changed since is never overwritten.
use std::collections::HashSet;

use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::DreamScope;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedRecord {
    pub id: String,
    pub scope: String,
    /// `memory` or `guidance`.
    pub kind: String,
    pub subject: String,
    pub attribute: String,
    pub claim_scope: String,
    pub polarity: String,
    pub conditions: String,
    pub target: Option<String>,
    pub tier: String,
    pub text: String,
    pub qualifiers: Vec<String>,
    /// Ids of the Observations the record rests on.
    pub evidence: Vec<String>,
    pub status: String,
    /// 0 until the record is first approved.
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DreamChange {
    pub id: String,
    pub dream_id: String,
    pub scope: String,
    pub operation: String,
    pub record_id: Option<String>,
    /// Records the change replaces or relates, for `merge`, `split` and `flag_conflict`.
    pub inputs: Vec<String>,
    /// The record version the change edits; approval requires it to be current.
    pub base_version: Option<i64>,
    pub text: Option<String>,
    pub detail: Value,
    pub evidence: Vec<String>,
    pub status: String,
    pub reason: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
}

/// A comprehension case a Guidance item passed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegressionCase {
    pub change_id: String,
    /// The request shown to the runtime model.
    pub episode: String,
    /// Whether the item applies to it.
    pub applies: bool,
    /// The runtime model that passed it.
    pub model: String,
    pub created_at: String,
}

/// Why the operator rejected a proposal.
pub const REJECTION_REASONS: [&str; 3] = ["wrong", "unclear", "not_now"];

const RECORD_COLUMNS: &str = "id,scope,kind,subject,attribute,claim_scope,polarity,conditions,\
     target,tier,text,qualifiers_json,evidence_json,status,version,created_at,updated_at";
const CHANGE_COLUMNS: &str = "id,dream_id,scope,operation,record_id,inputs_json,base_version,\
     text,detail_json,evidence_json,status,reason,created_at,decided_at";

/// The scope's records that are not rejected, dropped or replaced: what a dream builds on.
pub(crate) async fn current(pool: &SqlitePool, scope: DreamScope) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE scope=?1 AND status IN ('waiting','proposed','active') ORDER BY created_at, id"
    ))
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The key of an edit: its operation and each record it edits or joins, with the version it
/// was proposed on (none for a logged conflict).
pub(crate) type EditKey = (String, Vec<(String, Option<i64>)>);

/// The keys of the scope's pending proposals and logged conflicts: what a dream must not
/// propose again while it can still be approved.
pub(crate) async fn pending_edits(
    pool: &SqlitePool,
    scope: DreamScope,
) -> Result<HashSet<EditKey>> {
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE scope=?1 \
         AND operation IN ('rephrase','retire','reclassify','merge','split','flag_conflict') \
         AND status IN ('proposed','logged')"
    ))
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_change)
    .collect::<Result<_>>()?;
    Ok(changes
        .into_iter()
        .filter_map(|change| {
            let records = match change.operation.as_str() {
                "flag_conflict" => change.inputs.into_iter().map(|id| (id, None)).collect(),
                "merge" | "split" => change
                    .inputs
                    .into_iter()
                    .map(|id| {
                        let version = change.detail["inputVersions"][id.as_str()].as_i64();
                        (id, version)
                    })
                    .collect(),
                _ => change
                    .record_id
                    .into_iter()
                    .map(|id| (id, change.base_version))
                    .collect(),
            };
            edit_key(&change.operation, records)
        })
        .collect())
}

/// The key of an edit of `records` by `operation`, the same in whatever order they are named.
pub(crate) fn edit_key(
    operation: &str,
    mut records: Vec<(String, Option<i64>)>,
) -> Option<EditKey> {
    if records.is_empty() {
        return None;
    }
    records.sort();
    records.dedup();
    Some((operation.to_owned(), records))
}

/// The scope's approved Guidance, by target then age: what the next Epoch carries.
pub(crate) async fn active_guidance(
    pool: &SqlitePool,
    scope: DreamScope,
) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE scope=?1 AND kind='guidance' AND status='active' ORDER BY target, created_at, id"
    ))
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The prompt section for approved Guidance, empty when there is none.
pub(crate) fn guidance_section<'t>(items: impl IntoIterator<Item = &'t str>) -> String {
    let lines: Vec<String> = items.into_iter().map(|text| format!("- {text}")).collect();
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "## Learned guidance\nApproved from your work with the user. Apply an item only when its \
         condition holds, within existing tool permissions and the current task.\n\n{}",
        lines.join("\n")
    )
}

/// The scope's records, oldest first.
pub async fn list(pool: &SqlitePool, scope: DreamScope) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE scope=?1 ORDER BY created_at, id"
    ))
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The scope's journal, newest first.
pub async fn journal(pool: &SqlitePool, scope: DreamScope, limit: i64) -> Result<Vec<DreamChange>> {
    sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE scope=?1 \
         ORDER BY created_at DESC, rowid DESC LIMIT ?2"
    ))
    .bind(scope.as_str())
    .bind(limit)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_change)
    .collect()
}

pub(crate) async fn insert_record(
    tx: &mut Transaction<'_, Sqlite>,
    record: &DerivedRecord,
) -> Result<()> {
    sqlx::query(&format!(
        "INSERT INTO derived_records ({RECORD_COLUMNS}) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)"
    ))
    .bind(&record.id)
    .bind(&record.scope)
    .bind(&record.kind)
    .bind(&record.subject)
    .bind(&record.attribute)
    .bind(&record.claim_scope)
    .bind(&record.polarity)
    .bind(&record.conditions)
    .bind(&record.target)
    .bind(&record.tier)
    .bind(&record.text)
    .bind(to_json(&record.qualifiers))
    .bind(to_json(&record.evidence))
    .bind(&record.status)
    .bind(record.version)
    .bind(&record.created_at)
    .bind(&record.updated_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn insert_change(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
) -> Result<()> {
    sqlx::query(&format!(
        "INSERT INTO dream_changes ({CHANGE_COLUMNS}) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)"
    ))
    .bind(&change.id)
    .bind(&change.dream_id)
    .bind(&change.scope)
    .bind(&change.operation)
    .bind(&change.record_id)
    .bind(to_json(&change.inputs))
    .bind(change.base_version)
    .bind(&change.text)
    .bind(change.detail.to_string())
    .bind(to_json(&change.evidence))
    .bind(&change.status)
    .bind(&change.reason)
    .bind(&change.created_at)
    .bind(&change.decided_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Adds `evidence` to a record without touching its text or version.
pub(crate) async fn attach(
    tx: &mut Transaction<'_, Sqlite>,
    record_id: &str,
    evidence: &[String],
) -> Result<()> {
    let current: String =
        sqlx::query_scalar("SELECT evidence_json FROM derived_records WHERE id=?1")
            .bind(record_id)
            .fetch_one(&mut **tx)
            .await?;
    let mut ids: Vec<String> = serde_json::from_str(&current).unwrap_or_default();
    for id in evidence {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    sqlx::query("UPDATE derived_records SET evidence_json=?2, updated_at=?3 WHERE id=?1")
        .bind(record_id)
        .bind(to_json(&ids))
        .bind(Utc::now().to_rfc3339())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The `add` of `record_id` still waiting for its comprehension test, if any.
pub(crate) async fn waiting_add(pool: &SqlitePool, record_id: &str) -> Result<Option<DreamChange>> {
    sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes \
         WHERE record_id=?1 AND operation='add' AND status='waiting' ORDER BY created_at DESC LIMIT 1"
    ))
    .bind(record_id)
    .fetch_optional(pool)
    .await?
    .as_ref()
    .map(map_change)
    .transpose()
}

/// Ends the wait of a Guidance item and its `add`: proposed with the wording that passed its
/// comprehension test, or dropped for `reason`.
pub(crate) async fn settle_waiting(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
    text: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let record_status = if change.status == "proposed" {
        "proposed"
    } else {
        "dropped"
    };
    sqlx::query(
        "UPDATE derived_records SET status=?2, text=?3, updated_at=?4 \
         WHERE id=?1 AND status='waiting'",
    )
    .bind(&change.record_id)
    .bind(record_status)
    .bind(text)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE dream_changes SET status=?2, text=?3, detail_json=?4, reason=?5 \
         WHERE id=?1 AND status='waiting'",
    )
    .bind(&change.id)
    .bind(&change.status)
    .bind(text)
    .bind(change.detail.to_string())
    .bind(&change.reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The comprehension cases Guidance item `record_id` passed, oldest first.
pub async fn cases(pool: &SqlitePool, record_id: &str) -> Result<Vec<RegressionCase>> {
    sqlx::query(
        "SELECT change_id, episode, applies, model, created_at FROM dream_regression_cases \
         WHERE record_id=?1 ORDER BY created_at, rowid",
    )
    .bind(record_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| {
        Ok(RegressionCase {
            change_id: row.try_get("change_id")?,
            episode: row.try_get("episode")?,
            applies: row.try_get("applies")?,
            model: row.try_get("model")?,
            created_at: row.try_get("created_at")?,
        })
    })
    .collect()
}

/// A comprehension case Guidance item `record_id` passed, rerun when the runtime model changes.
pub(crate) async fn insert_case(
    tx: &mut Transaction<'_, Sqlite>,
    record_id: &str,
    change_id: &str,
    episode: &str,
    applies: bool,
    model: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_regression_cases (id,record_id,change_id,episode,applies,model,created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(record_id)
    .bind(change_id)
    .bind(episode)
    .bind(applies)
    .bind(model)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

impl DreamChange {
    pub(crate) fn new(dream_id: &str, scope: DreamScope, operation: &str, status: &str) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            dream_id: dream_id.to_owned(),
            scope: scope.as_str().to_owned(),
            operation: operation.to_owned(),
            record_id: None,
            inputs: Vec::new(),
            base_version: None,
            text: None,
            detail: Value::Object(Default::default()),
            evidence: Vec::new(),
            status: status.to_owned(),
            reason: None,
            created_at: Utc::now().to_rfc3339(),
            decided_at: None,
        }
    }
}

/// Applies proposal `id`, refusing when `expected_version` or the version it was proposed on
/// is no longer the record's, and an edit of a record that is not yet active.
pub async fn approve(
    pool: &SqlitePool,
    id: &str,
    expected_version: Option<i64>,
) -> Result<DreamChange> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let change = pending(&mut tx, id).await?;
    let record_id = change
        .record_id
        .clone()
        .ok_or_else(|| AppError::Conflict(format!("{} cannot be approved", change.operation)))?;
    let record = record_in(&mut tx, &record_id).await?;
    if !matches!(record.status.as_str(), "waiting" | "proposed" | "active") {
        return Err(AppError::Conflict(format!(
            "the record is {} since this proposal",
            record.status
        )));
    }
    let creates = matches!(change.operation.as_str(), "add" | "merge" | "split");
    if !creates && record.status != "active" {
        return Err(AppError::Conflict(format!(
            "the record is {}; decide its own proposal first",
            record.status
        )));
    }
    if expected_version.is_some_and(|expected| expected != record.version)
        || change
            .base_version
            .is_some_and(|base| base != record.version)
    {
        return Err(AppError::Conflict(format!(
            "the record is at version {} since this proposal",
            record.version
        )));
    }
    for input in &change.inputs {
        let replaced = record_in(&mut tx, input).await?;
        let proposed_on = change.detail["inputVersions"][input.as_str()].as_i64();
        if proposed_on.is_some_and(|version| version != replaced.version)
            || !matches!(replaced.status.as_str(), "waiting" | "proposed" | "active")
        {
            return Err(AppError::Conflict(format!(
                "record {input} changed since this proposal"
            )));
        }
    }
    let now = Utc::now().to_rfc3339();
    match change.operation.as_str() {
        "add" | "merge" | "split" => {
            set_record(&mut tx, &record, "active", None, None, &change.id).await?;
            for extra in change.detail["parts"].as_array().into_iter().flatten() {
                if let Some(part) = extra.as_str().filter(|part| *part != record_id) {
                    let part = record_in(&mut tx, part).await?;
                    set_record(&mut tx, &part, "active", None, None, &change.id).await?;
                }
            }
            for input in &change.inputs {
                sqlx::query(
                    "UPDATE derived_records SET status='superseded', updated_at=?2 WHERE id=?1",
                )
                .bind(input)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
            }
        }
        "rephrase" => {
            let text = change.text.as_deref().unwrap_or(&record.text);
            set_record(&mut tx, &record, "active", Some(text), None, &change.id).await?;
            attach(&mut tx, &record_id, &change.evidence).await?;
        }
        "retire" => set_record(&mut tx, &record, "retired", None, None, &change.id).await?,
        "reclassify" => {
            let tier = change.detail["tier"].as_str().unwrap_or(&record.tier);
            set_record(
                &mut tx,
                &record,
                &record.status,
                None,
                Some(tier),
                &change.id,
            )
            .await?;
        }
        other => return Err(AppError::Conflict(format!("{other} cannot be approved"))),
    }
    decide(&mut tx, id, "approved", None).await?;
    let approved = change_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(approved)
}

/// Rejects proposal `id` for `reason` (wrong, unclear or not now); records it proposed are
/// kept as rejected.
pub async fn reject(pool: &SqlitePool, id: &str, reason: &str) -> Result<DreamChange> {
    if !REJECTION_REASONS.contains(&reason) {
        return Err(AppError::Validation(format!(
            "a rejection reason is one of {}",
            REJECTION_REASONS.join(", ")
        )));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let change = pending(&mut tx, id).await?;
    if matches!(change.operation.as_str(), "add" | "merge" | "split") {
        let mut created: Vec<String> = change.record_id.iter().cloned().collect();
        created.extend(
            change.detail["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
        for record in created {
            sqlx::query(
                "UPDATE derived_records SET status='rejected', updated_at=?2 \
                 WHERE id=?1 AND status IN ('waiting','proposed')",
            )
            .bind(record)
            .bind(Utc::now().to_rfc3339())
            .execute(&mut *tx)
            .await?;
        }
    }
    decide(&mut tx, id, "rejected", Some(reason)).await?;
    let rejected = change_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(rejected)
}

async fn pending(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<DreamChange> {
    let change = change_in(tx, id).await?;
    if change.status != "proposed" {
        return Err(AppError::Conflict(format!(
            "this change is {}, not a pending proposal",
            change.status
        )));
    }
    Ok(change)
}

async fn decide(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    status: &str,
    reason: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE dream_changes SET status=?2, reason=COALESCE(?3, reason), decided_at=?4 WHERE id=?1",
    )
    .bind(id)
    .bind(status)
    .bind(reason)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Moves `record` to its next version with `status`, and `text` or `tier` when they change.
async fn set_record(
    tx: &mut Transaction<'_, Sqlite>,
    record: &DerivedRecord,
    status: &str,
    text: Option<&str>,
    tier: Option<&str>,
    change_id: &str,
) -> Result<()> {
    let version = record.version + 1;
    let text = text.unwrap_or(&record.text);
    let now = Utc::now().to_rfc3339();
    let updated = sqlx::query(
        "UPDATE derived_records SET status=?2, text=?3, tier=?4, version=?5, updated_at=?6 \
         WHERE id=?1 AND version=?7",
    )
    .bind(&record.id)
    .bind(status)
    .bind(text)
    .bind(tier.unwrap_or(&record.tier))
    .bind(version)
    .bind(&now)
    .bind(record.version)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::Conflict(format!("record {} changed", record.id)));
    }
    let evidence: String =
        sqlx::query_scalar("SELECT evidence_json FROM derived_records WHERE id=?1")
            .bind(&record.id)
            .fetch_one(&mut **tx)
            .await?;
    sqlx::query(
        "INSERT INTO derived_record_versions \
         (record_id,version,text,qualifiers_json,evidence_json,change_id,created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )
    .bind(&record.id)
    .bind(version)
    .bind(text)
    .bind(to_json(&record.qualifiers))
    .bind(evidence)
    .bind(change_id)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn record_in(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<DerivedRecord> {
    let row = sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE id=?1"
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("record {id}")))?;
    map_record(&row)
}

async fn change_in(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<DreamChange> {
    let row = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE id=?1"
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("dream change {id}")))?;
    map_change(&row)
}

fn to_json(values: &[String]) -> String {
    serde_json::to_string(values).unwrap_or_else(|_| "[]".to_owned())
}

fn from_json(row: &SqliteRow, column: &str) -> Result<Vec<String>> {
    let raw: String = row.try_get(column)?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

fn map_record(row: &SqliteRow) -> Result<DerivedRecord> {
    Ok(DerivedRecord {
        id: row.try_get("id")?,
        scope: row.try_get("scope")?,
        kind: row.try_get("kind")?,
        subject: row.try_get("subject")?,
        attribute: row.try_get("attribute")?,
        claim_scope: row.try_get("claim_scope")?,
        polarity: row.try_get("polarity")?,
        conditions: row.try_get("conditions")?,
        target: row.try_get("target")?,
        tier: row.try_get("tier")?,
        text: row.try_get("text")?,
        qualifiers: from_json(row, "qualifiers_json")?,
        evidence: from_json(row, "evidence_json")?,
        status: row.try_get("status")?,
        version: row.try_get("version")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn map_change(row: &SqliteRow) -> Result<DreamChange> {
    let detail: String = row.try_get("detail_json")?;
    Ok(DreamChange {
        id: row.try_get("id")?,
        dream_id: row.try_get("dream_id")?,
        scope: row.try_get("scope")?,
        operation: row.try_get("operation")?,
        record_id: row.try_get("record_id")?,
        inputs: from_json(row, "inputs_json")?,
        base_version: row.try_get("base_version")?,
        text: row.try_get("text")?,
        detail: serde_json::from_str(&detail).unwrap_or(Value::Null),
        evidence: from_json(row, "evidence_json")?,
        status: row.try_get("status")?,
        reason: row.try_get("reason")?,
        created_at: row.try_get("created_at")?,
        decided_at: row.try_get("decided_at")?,
    })
}
