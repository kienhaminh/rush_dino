//! Derived records and the journal of dream changes (ADR 0035). The Dreamer applies every
//! change by itself, against the version it was written on, so a record that changed since is
//! never overwritten; each applied change keeps what an operator undo needs to restore it.
use std::collections::HashSet;

use chrono::Utc;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::{DreamScope, CONVERSATIONS};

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
    /// The recurring problem a Guidance item addresses.
    pub issue: Option<String>,
    pub tier: String,
    pub text: String,
    pub qualifiers: Vec<String>,
    /// Ids of the Observations the record rests on.
    pub evidence: Vec<String>,
    pub status: String,
    /// 0 until the record is first applied.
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
    /// The record version the change edits; applying requires it to be current.
    pub base_version: Option<i64>,
    pub text: Option<String>,
    pub detail: Value,
    pub evidence: Vec<String>,
    /// `waiting` (Guidance held for a second episode before its comprehension test),
    /// `applied`, `undone`, `dropped` or `logged`; changes from before the Dreamer applied
    /// everything itself may also read `approved`, `rejected` or `expired`.
    pub status: String,
    pub reason: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    /// `auto` for every change the Dreamer applied; `approval` only on changes from before.
    pub gate: Option<String>,
    /// Why an earlier change waited for approval.
    pub gate_reason: Option<String>,
    pub undone_at: Option<String>,
    /// The Pinned instruction a `pin_*` change edits, also its one `inputs` entry.
    pub pin_id: Option<String>,
}

/// The Pinned instruction operations: each names its pins in `inputs`, the first in `pin_id`.
pub(crate) const PIN_OPERATIONS: [&str; 3] = ["pin_rephrase", "pin_retire", "pin_delete"];

/// A comprehension case of a Guidance item, from its test or a rerun under a later model.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegressionCase {
    pub change_id: String,
    /// The request shown to the runtime model.
    pub episode: String,
    /// Whether the item applies to it.
    pub applies: bool,
    /// The runtime model that read it.
    pub model: String,
    /// Whether that model predicted `applies`.
    pub passed: bool,
    pub created_at: String,
}

/// Why the operator undid a change.
pub const UNDO_REASONS: [&str; 3] = ["wrong", "unclear", "not_now"];

const RECORD_COLUMNS: &str = "id,scope,kind,subject,attribute,claim_scope,polarity,conditions,\
     target,tier,text,qualifiers_json,evidence_json,status,version,created_at,updated_at,issue";
const CHANGE_COLUMNS: &str = "id,dream_id,scope,operation,record_id,inputs_json,base_version,\
     text,detail_json,evidence_json,status,reason,created_at,decided_at,gate,gate_reason,undone_at,\
     decided_by,pin_id";

/// The scope's records that are not rejected, dropped or replaced: what a dream builds on.
pub(crate) async fn current(pool: &SqlitePool, scope: &DreamScope) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE scope=?1 AND status IN ('waiting','active') ORDER BY created_at, id"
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

/// The keys of the scope's logged conflicts: what a dream must not
/// propose again.
pub(crate) async fn pending_edits(
    pool: &SqlitePool,
    scope: &DreamScope,
) -> Result<HashSet<EditKey>> {
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE scope=?1 \
         AND operation IN ('rephrase','retire','reclassify','merge','split','flag_conflict') \
         AND status='logged'"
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

/// The keys of edits a batch the operation bound cut short already applied: the batch reads its
/// Observations again from the checkpoint at `after`, so the same edit of the records as they
/// now stand must not apply twice. Each change names the batch end it came from.
pub(crate) async fn unfinished_edits(
    pool: &SqlitePool,
    scope: &DreamScope,
    after: i64,
) -> Result<HashSet<EditKey>> {
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE scope=?1 AND status='applied' \
         AND undone_at IS NULL AND json_extract(detail_json,'$.batchThrough') > ?2"
    ))
    .bind(scope.as_str())
    .bind(after)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_change)
    .collect::<Result<_>>()?;
    Ok(changes
        .into_iter()
        .filter_map(|change| {
            let named = match change.operation.as_str() {
                "merge" | "split" | "flag_conflict" => change.inputs.clone(),
                _ => change.record_id.iter().cloned().collect(),
            };
            let versions = &change.detail["undo"]["versions"];
            let records = named
                .into_iter()
                .map(|id| {
                    let version = versions[id.as_str()].as_i64();
                    (id, version)
                })
                .collect();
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

/// The scope's active Guidance, by target then age: what Main's next Epoch carries.
pub(crate) async fn active_guidance(
    pool: &SqlitePool,
    scope: &DreamScope,
) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE scope=?1 AND kind='guidance' AND status='active' \
         ORDER BY target, created_at, id"
    ))
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// Guidance for a shared prompt recipient. Named targets are delivered only where
/// that recipient is known, never through a shared prompt.
pub(crate) async fn global_guidance_section(pool: &SqlitePool, target: &str) -> Result<String> {
    let items = active_guidance(pool, &DreamScope::Global).await?;
    Ok(guidance_section(
        items
            .iter()
            .filter(|item| item.target.as_deref() == Some(target))
            .map(|item| item.text.as_str()),
    ))
}

/// Freezes named-agent Guidance into only the matching agent's prompt.
pub(crate) async fn add_agent_guidance(
    pool: &SqlitePool,
    include_team: bool,
    snapshot: &mut crate::epoch::EpochSnapshot,
) -> Result<()> {
    let items = active_guidance(pool, &DreamScope::Global).await?;
    for agent in &mut snapshot.agents {
        let target = format!("agent:{}", agent.name);
        let section = guidance_section(
            items
                .iter()
                .filter(|item| {
                    item.target.as_deref() == Some(target.as_str())
                        || (include_team && item.target.as_deref() == Some("team"))
                })
                .map(|item| item.text.as_str()),
        );
        if !section.is_empty() {
            agent.system_prompt.push_str("\n\n");
            agent.system_prompt.push_str(&section);
        }
    }
    Ok(())
}

/// Whether an active Guidance item of the scope was last tested under a model other than
/// `model`, so its regression suite must rerun.
pub(crate) async fn stale_regressions(
    pool: &SqlitePool,
    scope: &DreamScope,
    model: &str,
) -> Result<bool> {
    for item in active_guidance(pool, scope).await? {
        if cases(pool, &item.id)
            .await?
            .last()
            .is_some_and(|newest| newest.model != model)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The scope's most recently retired Guidance item of `issue`, compared normalized.
pub(crate) async fn retired_of_issue(
    pool: &SqlitePool,
    scope: &DreamScope,
    issue: &str,
) -> Result<Option<DerivedRecord>> {
    let retired: Vec<DerivedRecord> = sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE scope=?1 AND kind='guidance' AND status='retired' ORDER BY updated_at DESC, id"
    ))
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect::<Result<_>>()?;
    let issue = super::checks::normalize(issue);
    Ok(retired.into_iter().find(|record| {
        record
            .issue
            .as_deref()
            .is_some_and(|other| super::checks::normalize(other) == issue)
    }))
}

/// The Guidance section of the Epoch most recently bound to one of Main's conversations.
pub(crate) async fn newest_epoch_guidance(pool: &SqlitePool) -> Result<String> {
    let guidance: Option<Option<String>> = sqlx::query_scalar(&format!(
        "SELECT json_extract(e.layers_json,'$.guidance') FROM conversation_epoch_history h \
         JOIN prompt_epochs e ON e.id=h.epoch_id \
         WHERE h.conversation_id IN ({CONVERSATIONS}) \
         ORDER BY h.bound_at DESC, h.rowid DESC LIMIT 1"
    ))
    .fetch_optional(pool)
    .await?;
    Ok(guidance.flatten().unwrap_or_default())
}

/// The prompt section for active Guidance, empty when there is none.
pub(crate) fn guidance_section<'t>(items: impl IntoIterator<Item = &'t str>) -> String {
    let lines: Vec<String> = items.into_iter().map(|text| format!("- {text}")).collect();
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "## Learned guidance\nLearned from your work with the user. Apply an item only when its \
         condition holds, within existing tool permissions and the current task.\n\n{}",
        lines.join("\n")
    )
}

/// Active Memory records that share a word with `query`: most shared words first, then
/// newest; at most `limit`.
pub(crate) async fn search_memory(
    pool: &SqlitePool,
    query: &str,
    limit: usize,
) -> Result<Vec<DerivedRecord>> {
    let terms: Vec<String> = query
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.chars().count() > 1)
        .map(str::to_owned)
        .collect();
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let records = sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE kind='memory' AND status='active' \
         ORDER BY updated_at DESC, id"
    ))
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect::<Result<Vec<_>>>()?;
    let mut ranked: Vec<(usize, DerivedRecord)> = records
        .into_iter()
        .filter_map(|record| {
            let haystack =
                format!("{} {} {}", record.text, record.subject, record.attribute).to_lowercase();
            let shared = terms
                .iter()
                .filter(|term| haystack.contains(term.as_str()))
                .count();
            (shared > 0).then_some((shared, record))
        })
        .collect();
    // Stable: equal scores keep the newest-first order.
    ranked.sort_by_key(|(shared, _)| std::cmp::Reverse(*shared));
    Ok(ranked
        .into_iter()
        .take(limit)
        .map(|(_, record)| record)
        .collect())
}

/// The scope's records, oldest first, without the deleted ones.
pub async fn list(pool: &SqlitePool, scope: &DreamScope) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE scope=?1 AND status<>'deleted' \
         ORDER BY created_at, id"
    ))
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The scope's journal, newest first.
pub async fn journal(
    pool: &SqlitePool,
    scope: &DreamScope,
    limit: i64,
) -> Result<Vec<DreamChange>> {
    let rows = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS}, \
         (SELECT target FROM derived_records WHERE id=dream_changes.record_id) AS record_target, \
         (SELECT claim_scope FROM derived_records WHERE id=dream_changes.record_id AND kind='guidance' \
          AND status IN ('active','waiting')) AS guidance_scope \
         FROM dream_changes WHERE scope=?1 ORDER BY created_at DESC, rowid DESC LIMIT ?2"
    ))
    .bind(scope.as_str())
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter().map(|row| {
        let mut change = map_change(row)?;
        let target: Option<String> = row.try_get("record_target")?;
        let claim_scope: Option<String> = row.try_get("guidance_scope")?;
        if let Some(detail) = change.detail.as_object_mut().filter(|_| claim_scope.is_some() && !super::checks::guidance_target_supported(target.as_deref())) {
            detail.insert("deliveryWarning".to_owned(), json!(format!(
                "Guidance target {} cannot be newly applied until its delivery and evaluation are supported", target.as_deref().unwrap_or("<missing>")
            )));
        }
        Ok(change)
    }).collect()
}

pub(crate) async fn insert_record(
    tx: &mut Transaction<'_, Sqlite>,
    record: &DerivedRecord,
) -> Result<()> {
    sqlx::query(&format!(
        "INSERT INTO derived_records ({RECORD_COLUMNS}) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)"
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
    .bind(&record.issue)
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
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,NULL,NULL,?17)"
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
    .bind(&change.gate)
    .bind(&change.gate_reason)
    .bind(&change.pin_id)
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

/// The newest `add` of `record_id` still waiting for its comprehension test, if any.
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
        "UPDATE dream_changes SET status=?2, text=?3, detail_json=?4, reason=?5, gate=?6, \
         gate_reason=?7 WHERE id=?1 AND status='waiting'",
    )
    .bind(&change.id)
    .bind(&change.status)
    .bind(text)
    .bind(change.detail.to_string())
    .bind(&change.reason)
    .bind(&change.gate)
    .bind(&change.gate_reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The comprehension cases Guidance item `record_id` passed, oldest first.
pub async fn cases(pool: &SqlitePool, record_id: &str) -> Result<Vec<RegressionCase>> {
    sqlx::query(
        "SELECT change_id, episode, applies, model, passed, created_at FROM dream_regression_cases \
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
            passed: row.try_get("passed")?,
            created_at: row.try_get("created_at")?,
        })
    })
    .collect()
}

/// A comprehension case of Guidance item `record_id` read by `model`, rerun when the runtime
/// model changes.
pub(crate) async fn insert_case(
    tx: &mut Transaction<'_, Sqlite>,
    record_id: &str,
    change_id: &str,
    episode: &str,
    applies: bool,
    model: &str,
    passed: bool,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_regression_cases \
         (id,record_id,change_id,episode,applies,model,created_at,passed) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(record_id)
    .bind(change_id)
    .bind(episode)
    .bind(applies)
    .bind(model)
    .bind(Utc::now().to_rfc3339())
    .bind(passed)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

impl DreamChange {
    pub(crate) fn new(dream_id: &str, scope: &DreamScope, operation: &str, status: &str) -> Self {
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
            gate: None,
            gate_reason: None,
            undone_at: None,
            pin_id: None,
        }
    }
}

/// Writes a dream's `change` and applies it at once.
pub(crate) async fn insert_applied(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
) -> Result<()> {
    insert_change(tx, change).await?;
    apply_auto(tx, &change.id).await
}

/// Applies a written change in the dream's transaction.
pub(crate) async fn apply_auto(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<()> {
    let change = change_in(tx, id).await?;
    apply_in(tx, &change).await?;
    sqlx::query(
        "UPDATE dream_changes SET status='applied', decided_at=?2, gate='auto', gate_reason=NULL \
         WHERE id=?1",
    )
    .bind(id)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Drops a change that could not apply, with `reason`.
pub(crate) async fn drop_change(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    reason: &str,
) -> Result<()> {
    sqlx::query("UPDATE dream_changes SET status='dropped', reason=?2 WHERE id=?1")
        .bind(id)
        .bind(reason)
        .execute(&mut **tx)
        .await?;
    // The records an unapplied add, merge or split wrote would otherwise stay proposed for good.
    let change = change_in(tx, id).await?;
    for record in created_by(&change) {
        sqlx::query(
            "UPDATE derived_records SET status='dropped', updated_at=?2 \
             WHERE id=?1 AND status='proposed'",
        )
        .bind(&record)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Writes `change` to its records and keeps what undo needs to restore them.
async fn apply_in(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<()> {
    if PIN_OPERATIONS.contains(&change.operation.as_str()) {
        return apply_pin(tx, change).await;
    }
    let record_id = change
        .record_id
        .clone()
        .ok_or_else(|| AppError::Conflict(format!("{} cannot be applied", change.operation)))?;
    let record = record_in(tx, &record_id).await?;
    if change.operation == "return" {
        if record.status != "retired" {
            return Err(AppError::Conflict(format!(
                "the record is {} since this proposal",
                record.status
            )));
        }
    } else if !matches!(record.status.as_str(), "waiting" | "proposed" | "active") {
        return Err(AppError::Conflict(format!(
            "the record is {} since this proposal",
            record.status
        )));
    }
    if matches!(
        change.operation.as_str(),
        "add" | "merge" | "split" | "rephrase" | "return"
    ) {
        ensure_deliverable(&record)?;
        for id in created_by(change).iter().filter(|id| **id != record_id) {
            ensure_deliverable(&record_in(tx, id).await?)?;
        }
    }
    let creates = matches!(change.operation.as_str(), "add" | "merge" | "split");
    if !creates && change.operation != "return" && record.status != "active" {
        return Err(AppError::Conflict(format!(
            "the record is {}; its own change applies first",
            record.status
        )));
    }
    if change
        .base_version
        .is_some_and(|base| base != record.version)
    {
        return Err(AppError::Conflict(format!(
            "the record is at version {} since this proposal",
            record.version
        )));
    }
    let mut replaced = Vec::new();
    for input in &change.inputs {
        let input_record = record_in(tx, input).await?;
        let proposed_on = change.detail["inputVersions"][input.as_str()].as_i64();
        if proposed_on.is_some_and(|version| version != input_record.version)
            || !matches!(
                input_record.status.as_str(),
                "waiting" | "proposed" | "active"
            )
        {
            return Err(AppError::Conflict(format!(
                "record {input} changed since this proposal"
            )));
        }
        if change.operation == "merge"
            && record.kind == "guidance"
            && (input_record.kind != "guidance" || input_record.target != record.target)
        {
            return Err(AppError::Conflict(
                "a Guidance merge requires the same target for every input".to_owned(),
            ));
        }
        replaced.push(input_record);
    }
    let created = created_by(change);
    let restore: Vec<DerivedRecord> = if creates {
        replaced.clone()
    } else {
        vec![record.clone()]
    };
    match change.operation.as_str() {
        "add" | "merge" | "split" => {
            set_record(tx, &record, "active", None, None, &change.id).await?;
            for part in created.iter().filter(|part| **part != record_id) {
                let part = record_in(tx, part).await?;
                set_record(tx, &part, "active", None, None, &change.id).await?;
            }
            // A new version, so an undo of the change that wrote an input sees it moved on.
            for input in &replaced {
                set_record(tx, input, "superseded", None, None, &change.id).await?;
            }
        }
        "rephrase" => {
            let text = change.text.as_deref().unwrap_or(&record.text);
            set_record(tx, &record, "active", Some(text), None, &change.id).await?;
            attach(tx, &record_id, &change.evidence).await?;
        }
        "retire" => set_record(tx, &record, "retired", None, None, &change.id).await?,
        // The text moves to this change; the row stays for what references it.
        "delete" => {
            set_record(tx, &record, "deleted", Some(""), None, &change.id).await?;
            sqlx::query("UPDATE dream_changes SET text=COALESCE(text, ?2) WHERE id=?1")
                .bind(&change.id)
                .bind(&record.text)
                .execute(&mut **tx)
                .await?;
        }
        "return" => {
            set_record(tx, &record, "active", None, None, &change.id).await?;
            attach(tx, &record_id, &change.evidence).await?;
        }
        "reclassify" => {
            let tier = change.detail["tier"].as_str().unwrap_or(&record.tier);
            set_record(tx, &record, &record.status, None, Some(tier), &change.id).await?;
        }
        other => return Err(AppError::Conflict(format!("{other} cannot be applied"))),
    }
    let mut versions = serde_json::Map::new();
    for id in created
        .iter()
        .chain(restore.iter().map(|record| &record.id))
    {
        versions.insert(id.clone(), Value::from(record_in(tx, id).await?.version));
    }
    let mut detail = change.detail.clone();
    if let Some(object) = detail.as_object_mut() {
        object.insert(
            "undo".to_owned(),
            json!({"created": created, "restore": restore, "versions": versions}),
        );
    }
    sqlx::query("UPDATE dream_changes SET detail_json=?2 WHERE id=?1")
        .bind(&change.id)
        .bind(detail.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Writes `pin_*` change `change` to its pin, when it is still active at the version it was
/// written on, and keeps its snapshot for undo.
async fn apply_pin(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<()> {
    use crate::pinned_instructions::{self as pins, PinEdit};
    let id = change
        .pin_id
        .as_deref()
        .filter(|id| change.inputs.len() == 1 && change.inputs[0] == *id)
        .ok_or_else(|| AppError::Conflict("a pin change names one pin".to_owned()))?;
    let before = pins::snapshot_in(tx, id).await?;
    let written_on = change.detail["pinVersions"][id].as_str();
    if !before.is_active() || written_on.is_some_and(|version| version != before.updated_at) {
        return Err(AppError::Conflict(format!(
            "pin {id} changed since this change"
        )));
    }
    let text = change.text.as_deref().unwrap_or_default();
    let edit = match change.operation.as_str() {
        "pin_rephrase" => PinEdit::Rephrase { text },
        "pin_retire" => PinEdit::Retire,
        "pin_delete" => PinEdit::Delete,
        other => return Err(AppError::Conflict(format!("{other} is no pin change"))),
    };
    pins::edit_in(tx, &before, edit).await?;
    let versions = json!({id: pins::snapshot_in(tx, id).await?.updated_at});
    let before = [before];
    sqlx::query(
        "UPDATE dream_changes SET detail_json=json_set(detail_json,'$.undo',json(?2)) WHERE id=?1",
    )
    .bind(&change.id)
    .bind(json!({"pins": before, "versions": versions}).to_string())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Returns the pin of applied `pin_*` change `change` to what it was before it.
async fn undo_pin(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<()> {
    use crate::pinned_instructions::{self as pins, PinSnapshot};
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

fn ensure_deliverable(record: &DerivedRecord) -> Result<()> {
    if record.kind == "guidance"
        && !super::checks::guidance_target_supported(record.target.as_deref())
    {
        return Err(AppError::Conflict(format!(
            "Guidance target {} is not supported for delivery in this scope",
            record.target.as_deref().unwrap_or("<missing>")
        )));
    }
    Ok(())
}

/// The records an `add`, `merge` or `split` creates.
fn created_by(change: &DreamChange) -> Vec<String> {
    if !matches!(change.operation.as_str(), "add" | "merge" | "split") {
        return Vec::new();
    }
    let mut created: Vec<String> = change.record_id.iter().cloned().collect();
    for part in change.detail["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !created.iter().any(|id| id == part) {
            created.push(part.to_owned());
        }
    }
    created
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
    Ok(())
}

/// The id of the newest applied change that admitted record `?1`'s current wording.
pub(crate) const ADMISSION: &str = "SELECT id FROM dream_changes \
     WHERE (record_id=?1 OR EXISTS (SELECT 1 FROM json_each(json_extract(detail_json,'$.parts')) \
       WHERE value=?1)) \
     AND operation IN ('add','merge','split','rephrase','return') \
     AND status IN ('applied','approved') AND undone_at IS NULL \
     ORDER BY decided_at DESC, rowid DESC LIMIT 1";

/// The id of the newest applied change that admitted record `?1`, undone or not: what a
/// reverted item was measured under.
pub(crate) const LAST_ADMISSION: &str = "SELECT id FROM dream_changes \
     WHERE (record_id=?1 OR EXISTS (SELECT 1 FROM json_each(json_extract(detail_json,'$.parts')) \
       WHERE value=?1)) \
     AND operation IN ('add','merge','split','rephrase','return') \
     AND status IN ('applied','approved') \
     ORDER BY decided_at DESC, rowid DESC LIMIT 1";

/// The newest applied change that admitted `record_id`'s current wording (its `add`, `merge`,
/// `split`, `rephrase` or `return`, not undone), with when it was decided.
pub(crate) async fn admission(
    pool: &SqlitePool,
    record_id: &str,
) -> Result<Option<(String, chrono::DateTime<Utc>)>> {
    let row: Option<(String, Option<String>)> = sqlx::query_as(&format!(
        "SELECT id, decided_at FROM dream_changes WHERE id IS ({ADMISSION})"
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
        scope: field("scope"),
        kind: field("kind"),
        subject: field("subject"),
        attribute: field("attribute"),
        claim_scope: field("claimScope"),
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
        crate::pinned_instructions::registered_attribute(pool, attribute)
            .await?
            .unwrap_or_else(|| attribute.to_owned()),
    )
}

/// The newest undo, rejection or expiry of a change that wrote the claim key (subject,
/// attribute, claim scope) in `scope`: its change id and when it was decided. None once a
/// later change of the key applied or was approved and stands.
pub(crate) async fn rejection_of(
    pool: &SqlitePool,
    scope: &DreamScope,
    subject: &str,
    attribute: &str,
    claim_scope: &str,
) -> Result<Option<(String, chrono::DateTime<Utc>)>> {
    let rows = sqlx::query(
        "SELECT c.id, COALESCE(c.undone_at, c.decided_at) AS at, r.subject, r.attribute, \
         r.claim_scope, c.status, c.undone_at \
         FROM dream_changes c JOIN derived_records r ON r.id=c.record_id \
         WHERE c.scope=?1 AND c.operation IN ('add','merge','split','rephrase') \
         AND c.status IN ('rejected','applied','approved')",
    )
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?;
    let key = |subject: &str, attribute: &str, claim_scope: &str| {
        [subject, attribute, claim_scope].map(super::checks::normalize)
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
    scope: &DreamScope,
    operation: &str,
    records: &[String],
) -> Result<Option<(String, chrono::DateTime<Utc>)>> {
    let family = match operation {
        "retire" | "delete" => "?2,'retire','delete'",
        "pin_retire" | "pin_delete" => "?2,'pin_retire','pin_delete'",
        _ => "?2",
    };
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE scope=?1 AND operation IN ({family}) \
         AND (status='rejected' OR undone_at IS NOT NULL)"
    ))
    .bind(scope.as_str())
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
        issue: row.try_get("issue")?,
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
        status: shown_status(row)?,
        reason: row.try_get("reason")?,
        created_at: row.try_get("created_at")?,
        decided_at: row.try_get("decided_at")?,
        gate: row.try_get("gate")?,
        gate_reason: row.try_get("gate_reason")?,
        undone_at: row.try_get("undone_at")?,
        pin_id: row.try_get("pin_id")?,
    })
}

/// The stored status, or `undone` and `expired` for an undone change and a proposal that
/// expired unanswered.
fn shown_status(row: &SqliteRow) -> Result<String> {
    let status: String = row.try_get("status")?;
    let undone: Option<String> = row.try_get("undone_at")?;
    let decided_by: Option<String> = row.try_get("decided_by")?;
    Ok(if undone.is_some() {
        "undone".to_owned()
    } else if decided_by.as_deref() == Some("expiry") {
        "expired".to_owned()
    } else {
        status
    })
}

/// One entry of Brain's changelog: what a bot added, edited, retired or deleted.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainChange {
    /// The dream change, or the pin for a pin Main created from the user's words.
    pub id: String,
    pub at: String,
    /// `dreamer`; for a pin's creation, `main` when Main pinned the user's words, or
    /// `operator` for a pin from the former operator route.
    pub actor: String,
    /// `memory`, `guidance` or `pin`.
    pub kind: String,
    /// `added`, `edited`, `retired` or `deleted`.
    pub action: String,
    /// The stored operation, such as `rephrase` or `pin_delete`.
    pub operation: String,
    /// The text after the change; for a retire or delete, the text it took away.
    pub text: Option<String>,
    /// The text before an edit.
    pub previous_text: Option<String>,
    /// The user's own words of a pin, kept across the Dreamer's rewrites.
    pub original_text: Option<String>,
    pub reason: Option<String>,
    pub record_id: Option<String>,
    /// The claim attribute of the record or pin it changed.
    pub attribute: Option<String>,
    pub pin_id: Option<String>,
    pub dream_id: Option<String>,
    /// Whether the operator can undo it now.
    pub undoable: bool,
    pub undone_at: Option<String>,
}

/// Operations Brain's changelog shows; evidence attaches and logged conflicts change no text.
const CHANGELOG_OPERATIONS: &str = "'add','merge','split','rephrase','retire','return','delete',\
     'reclassify','pin_rephrase','pin_retire','pin_delete'";

/// Brain's changelog, newest first: the applied dream changes of `scope` and the pins Main
/// created from the user's words.
pub async fn changelog(
    pool: &SqlitePool,
    scope: &DreamScope,
    limit: i64,
) -> Result<Vec<BrainChange>> {
    let rows = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS}, (SELECT kind FROM derived_records WHERE id=dream_changes.record_id) \
         AS record_kind, COALESCE((SELECT attribute FROM derived_records \
           WHERE id=dream_changes.record_id), (SELECT attribute FROM pinned_instructions \
           WHERE id=dream_changes.pin_id)) AS attribute, {UNDOABLE} AS undoable FROM dream_changes \
         WHERE scope=?1 AND status IN ('applied','approved') \
         AND operation IN ({CHANGELOG_OPERATIONS}) ORDER BY decided_at DESC, rowid DESC LIMIT ?2"
    ))
    .bind(scope.as_str())
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in &rows {
        let change = map_change(row)?;
        let kind: Option<String> = row.try_get("record_kind")?;
        let undoable: bool = row.try_get("undoable")?;
        let mut entry = change_entry(change, kind, undoable);
        entry.attribute = row.try_get("attribute")?;
        entries.push(entry);
    }
    let pins = sqlx::query(
        "SELECT p.id, p.created_at, p.attribute, p.source_message_id IS NOT NULL AS from_main, \
         CASE WHEN p.deleted_at IS NULL THEN COALESCE(p.original_text, p.text) ELSE \
           (SELECT json_extract(c.detail_json,'$.undo.pins[0].originalText') FROM dream_changes c \
            WHERE c.pin_id=p.id AND c.operation='pin_delete' ORDER BY c.rowid DESC LIMIT 1) END \
         AS words FROM pinned_instructions p ORDER BY p.created_at DESC, p.rowid DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    for row in &pins {
        let words: Option<String> = row.try_get("words")?;
        let from_main: bool = row.try_get("from_main")?;
        entries.push(BrainChange {
            id: row.try_get("id")?,
            at: row.try_get("created_at")?,
            // Pins without a source message came from the operator's former pin route.
            actor: if from_main { "main" } else { "operator" }.to_owned(),
            kind: "pin".to_owned(),
            action: "added".to_owned(),
            operation: "pin_add".to_owned(),
            text: words.clone(),
            previous_text: None,
            original_text: words,
            reason: None,
            record_id: None,
            attribute: row.try_get("attribute")?,
            pin_id: row.try_get("id")?,
            dream_id: None,
            undoable: false,
            undone_at: None,
        });
    }
    entries.sort_by(|a, b| b.at.cmp(&a.at));
    entries.truncate(usize::try_from(limit).unwrap_or(0));
    Ok(entries)
}

/// Whether undo can restore a change now, as far as a read can tell: it was applied by the
/// Dreamer, is not undone, and nothing it wrote moved on since.
const UNDOABLE: &str = "(status='applied' AND undone_at IS NULL AND NOT EXISTS (\
     SELECT 1 FROM json_each(COALESCE(json_extract(detail_json,'$.undo.versions'),'{}')) v \
     WHERE v.value IS NOT COALESCE((SELECT version FROM derived_records WHERE id=v.key), \
       (SELECT updated_at FROM pinned_instructions WHERE id=v.key))))";

fn change_entry(change: DreamChange, record_kind: Option<String>, undoable: bool) -> BrainChange {
    let operation = change.operation.as_str();
    let pin = PIN_OPERATIONS.contains(&operation);
    let undo = &change.detail["undo"];
    let before = if pin {
        &undo["pins"][0]
    } else {
        &undo["restore"][0]
    };
    let before_text = before["text"].as_str().map(str::to_owned);
    let action = match operation {
        "add" | "split" => "added",
        "retire" | "pin_retire" => "retired",
        "delete" | "pin_delete" => "deleted",
        _ => "edited",
    };
    let text = match operation {
        // A retire or delete shows the text it took away.
        "retire" | "reclassify" | "return" | "delete" | "pin_retire" | "pin_delete" => {
            change.text.clone().or_else(|| before_text.clone())
        }
        _ => change.text.clone(),
    };
    let previous_text = match operation {
        "rephrase" | "pin_rephrase" => before_text,
        // A merge replaced every input.
        "merge" => {
            let texts: Vec<&str> = undo["restore"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|record| record["text"].as_str())
                .collect();
            (!texts.is_empty()).then(|| texts.join("\n"))
        }
        _ => None,
    };
    BrainChange {
        at: change
            .decided_at
            .clone()
            .unwrap_or_else(|| change.created_at.clone()),
        actor: "dreamer".to_owned(),
        kind: if pin {
            "pin".to_owned()
        } else {
            record_kind.unwrap_or_else(|| "memory".to_owned())
        },
        action: action.to_owned(),
        operation: change.operation.clone(),
        text,
        previous_text,
        original_text: pin
            .then(|| before["originalText"].as_str().map(str::to_owned))
            .flatten(),
        reason: change.reason.clone(),
        record_id: change.record_id.clone(),
        attribute: None,
        pin_id: change.pin_id.clone(),
        dream_id: Some(change.dream_id.clone()),
        undoable,
        undone_at: change.undone_at.clone(),
        id: change.id,
    }
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
