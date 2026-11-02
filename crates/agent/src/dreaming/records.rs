//! Derived records and the journal of dream changes (ADR 0035). In this slice every change
//! that alters what reaches prompts is a proposal the operator approves or rejects; attaching
//! evidence to a record, which leaves its text alone, applies at once. Approval writes against
//! the version the change was proposed on, so a record that changed since is never overwritten.
use std::{collections::HashSet, path::Path};

use chrono::Utc;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::{conversations_of, DreamScope};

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
    /// `waiting`, `proposed`, `applied`, `approved`, `rejected`, `expired` (rejected as not now
    /// because nobody answered), `undone`, `dropped` or `logged`.
    pub status: String,
    pub reason: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    /// `auto` when the change applies with undo, `approval` when it waits for the operator.
    pub gate: Option<String>,
    /// Why the change waits for approval.
    pub gate_reason: Option<String>,
    pub undone_at: Option<String>,
}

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

/// Why the operator rejected a proposal.
pub const REJECTION_REASONS: [&str; 3] = ["wrong", "unclear", "not_now"];

const RECORD_COLUMNS: &str = "id,scope,kind,subject,attribute,claim_scope,polarity,conditions,\
     target,tier,text,qualifiers_json,evidence_json,status,version,created_at,updated_at,issue";
const CHANGE_COLUMNS: &str = "id,dream_id,scope,operation,record_id,inputs_json,base_version,\
     text,detail_json,evidence_json,status,reason,created_at,decided_at,gate,gate_reason,undone_at,\
     decided_by";

/// The scope's records that are not rejected, dropped or replaced: what a dream builds on.
pub(crate) async fn current(pool: &SqlitePool, scope: &DreamScope) -> Result<Vec<DerivedRecord>> {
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
    scope: &DreamScope,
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

/// The scope's approved Guidance, by target then age. For the global dream it is the Guidance
/// outside any one Project, which Main's next Epoch carries; for a Project dream, that
/// Project's. Project Guidance never reaches Main.
pub(crate) async fn active_guidance(
    pool: &SqlitePool,
    scope: &DreamScope,
) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE scope=?1 AND kind='guidance' AND status='active' \
         AND ((?2 IS NULL AND claim_scope NOT LIKE 'project:%') OR claim_scope='project:' || ?2) \
         ORDER BY target, created_at, id"
    ))
    .bind(scope.as_str())
    .bind(scope.project())
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// Project `project`'s approved Guidance, whichever dream wrote it, by target then age: what
/// its conversations' next Epoch carries, and no other Project's.
pub(crate) async fn project_guidance(
    pool: &SqlitePool,
    project: &str,
) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE kind='guidance' AND status='active' AND claim_scope='project:' || ?1 \
         ORDER BY target, created_at, id"
    ))
    .bind(project)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The prompt section of Project `project`'s approved Guidance, for the Project's Main session
/// and its PM; empty when there is none or it cannot be read.
pub(crate) async fn project_guidance_section(pool: &SqlitePool, project: &str) -> String {
    match project_guidance(pool, project).await {
        Ok(items) => guidance_section(
            items
                .iter()
                .filter(|item| item.target.as_deref() == Some("project"))
                .map(|item| item.text.as_str()),
        ),
        Err(error) => {
            tracing::warn!(project, "Project guidance unavailable: {error}");
            String::new()
        }
    }
}

/// Global Guidance for a shared prompt recipient. Named targets are delivered only where
/// that recipient is known, never through a shared prompt.
pub(crate) async fn global_guidance_section(pool: &SqlitePool, target: &str) -> String {
    match active_guidance(pool, &DreamScope::Global).await {
        Ok(items) => guidance_section(
            items
                .iter()
                .filter(|item| item.target.as_deref() == Some(target))
                .map(|item| item.text.as_str()),
        ),
        Err(error) => {
            tracing::warn!("approved guidance unavailable: {error}");
            String::new()
        }
    }
}

/// Freezes named-agent Guidance into only the matching agent's prompt.
pub(crate) async fn add_agent_guidance(
    pool: &SqlitePool,
    project: Option<&str>,
    include_team: bool,
    snapshot: &mut crate::epoch::EpochSnapshot,
) {
    let items = match project {
        Some(project) => project_guidance(pool, project).await,
        None => active_guidance(pool, &DreamScope::Global).await,
    };
    match items {
        Ok(items) => {
            for agent in &mut snapshot.agents {
                let target = format!("agent:{}", agent.name);
                let section = guidance_section(
                    items
                        .iter()
                        .filter(|item| {
                            item.target.as_deref() == Some(target.as_str())
                                || (include_team
                                    && project.is_none()
                                    && item.target.as_deref() == Some("team"))
                        })
                        .map(|item| item.text.as_str()),
                );
                if !section.is_empty() {
                    agent.system_prompt.push_str("\n\n");
                    agent.system_prompt.push_str(&section);
                }
            }
        }
        Err(error) => tracing::warn!(?project, "agent guidance unavailable: {error}"),
    }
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

/// Whether a proposed return of a Guidance item of `issue` waits for the operator.
pub(crate) async fn returning_of_issue(
    pool: &SqlitePool,
    scope: &DreamScope,
    issue: &str,
) -> Result<bool> {
    let issues: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT r.issue FROM dream_changes c JOIN derived_records r ON r.id=c.record_id \
         WHERE c.scope=?1 AND c.operation='return' AND c.status='proposed'",
    )
    .bind(scope.as_str())
    .fetch_all(pool)
    .await?;
    let issue = super::checks::normalize(issue);
    Ok(issues
        .into_iter()
        .flatten()
        .any(|other| super::checks::normalize(&other) == issue))
}

/// The Guidance section of the Epoch most recently bound to one of the scope's conversations.
pub(crate) async fn newest_epoch_guidance(pool: &SqlitePool, scope: &DreamScope) -> Result<String> {
    let guidance: Option<Option<String>> = sqlx::query_scalar(&format!(
        "SELECT json_extract(e.layers_json,'$.guidance') FROM conversation_epoch_history h \
         JOIN prompt_epochs e ON e.id=h.epoch_id \
         WHERE h.conversation_id IN ({}) \
         ORDER BY h.bound_at DESC, h.rowid DESC LIMIT 1",
        conversations_of(1)
    ))
    .bind(scope.project())
    .fetch_optional(pool)
    .await?;
    Ok(guidance.flatten().unwrap_or_default())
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

/// Active Memory records of one dream scope (`global` or a Project id) that share a word with
/// `query`: most shared words first, then newest; at most `limit`.
pub(crate) async fn search_memory(
    pool: &SqlitePool,
    scope: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<DerivedRecord>> {
    search_memory_in(pool, Some(&[scope]), query, limit).await
}

/// Like [`search_memory`] over several scopes, or every scope when `scopes` is `None`.
pub(crate) async fn search_memory_in(
    pool: &SqlitePool,
    scopes: Option<&[&str]>,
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
         AND (?1 IS NULL OR scope IN (SELECT value FROM json_each(?1))) \
         ORDER BY updated_at DESC, id"
    ))
    .bind(scopes.map(|scopes| serde_json::to_string(scopes).unwrap_or_else(|_| "[]".to_owned())))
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

/// The scope's records, oldest first.
pub async fn list(pool: &SqlitePool, scope: &DreamScope) -> Result<Vec<DerivedRecord>> {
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
pub async fn journal(
    pool: &SqlitePool,
    scope: &DreamScope,
    limit: i64,
) -> Result<Vec<DreamChange>> {
    let rows = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS}, \
         (SELECT target FROM derived_records WHERE id=dream_changes.record_id) AS record_target, \
         (SELECT claim_scope FROM derived_records WHERE id=dream_changes.record_id AND kind='guidance' \
          AND status IN ('active','waiting','proposed')) AS guidance_scope \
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
        if let Some(detail) = change.detail.as_object_mut().filter(|_| claim_scope.as_deref().is_some_and(|scope| !super::checks::guidance_target_supported(target.as_deref(), scope))) {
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
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,NULL,NULL)"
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

/// The newest `add` of `record_id` in `status` (`waiting` or `proposed`), if any.
pub(crate) async fn pending_add(
    pool: &SqlitePool,
    record_id: &str,
    status: &str,
) -> Result<Option<DreamChange>> {
    sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes \
         WHERE record_id=?1 AND operation='add' AND status=?2 ORDER BY created_at DESC LIMIT 1"
    ))
    .bind(record_id)
    .bind(status)
    .fetch_optional(pool)
    .await?
    .as_ref()
    .map(map_change)
    .transpose()
}

/// Sets the gate of proposed change `change` anew, so commit applies it when the gate lets it
/// through; `false` when the operator decided it meanwhile.
pub(crate) async fn regate(tx: &mut Transaction<'_, Sqlite>, change: &DreamChange) -> Result<bool> {
    let regated = sqlx::query(
        "UPDATE dream_changes SET gate=?2, gate_reason=?3, detail_json=?4 \
         WHERE id=?1 AND status='proposed'",
    )
    .bind(&change.id)
    .bind(&change.gate)
    .bind(&change.gate_reason)
    .bind(change.detail.to_string())
    .execute(&mut **tx)
    .await?;
    Ok(regated.rows_affected() == 1)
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
        }
    }

    /// Sets the gate: applied with undo when `waits` is `None`, else waiting for approval.
    pub(crate) fn gated(&mut self, waits: Option<String>) {
        self.gate = Some(if waits.is_some() { "approval" } else { "auto" }.to_owned());
        self.gate_reason = waits;
    }
}

/// Applies proposal `id`, refusing when `expected_version` or the version it was proposed on
/// is no longer the record's, an edit of a record that is not yet active, and an outdated mark
/// of a document whose content changed since; `home` holds the Projects' Libraries.
pub async fn approve(
    pool: &SqlitePool,
    home: &Path,
    id: &str,
    expected_version: Option<i64>,
) -> Result<DreamChange> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let change = pending(&mut tx, id).await?;
    super::library::check_current(pool, home, &change).await?;
    apply_in(&mut tx, &change, expected_version).await?;
    decide(&mut tx, id, "approved", None, "operator").await?;
    let approved = change_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(approved)
}

/// Writes a dream-proposed `change`: applied at once when the gate lets it through, else
/// counted among dream `dream_id`'s approvals.
pub(crate) async fn insert_gated(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
    dream_id: &str,
) -> Result<()> {
    insert_change(tx, change).await?;
    if change.gate.as_deref() == Some("auto") {
        apply_auto(tx, &change.id).await
    } else {
        super::runs::count_approvals(tx, dream_id, 1).await
    }
}

/// Applies a change the gate lets through, in the dream's transaction.
pub(crate) async fn apply_auto(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<()> {
    let change = change_in(tx, id).await?;
    apply_in(tx, &change, None).await?;
    sqlx::query("UPDATE dream_changes SET status='applied', decided_at=?2 WHERE id=?1")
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
    Ok(())
}

/// Drops proposal `id` for `reason`, unless the operator decided it meanwhile.
pub(crate) async fn drop_proposed(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    reason: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE dream_changes SET status='dropped', reason=?2 WHERE id=?1 AND status='proposed'",
    )
    .bind(id)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Writes `change` to its records and keeps what undo needs to restore them.
async fn apply_in(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
    expected_version: Option<i64>,
) -> Result<()> {
    if super::library::OPERATIONS.contains(&change.operation.as_str()) {
        let undo = super::library::apply(tx, change).await?;
        let mut detail = change.detail.clone();
        detail["undo"] = undo;
        sqlx::query("UPDATE dream_changes SET detail_json=?2 WHERE id=?1")
            .bind(&change.id)
            .bind(detail.to_string())
            .execute(&mut **tx)
            .await?;
        return Ok(());
    }
    let record_id = change
        .record_id
        .clone()
        .ok_or_else(|| AppError::Conflict(format!("{} cannot be approved", change.operation)))?;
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
        "return" => {
            set_record(tx, &record, "active", None, None, &change.id).await?;
            attach(tx, &record_id, &change.evidence).await?;
        }
        "reclassify" => {
            let tier = change.detail["tier"].as_str().unwrap_or(&record.tier);
            set_record(tx, &record, &record.status, None, Some(tier), &change.id).await?;
        }
        other => return Err(AppError::Conflict(format!("{other} cannot be approved"))),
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

fn ensure_deliverable(record: &DerivedRecord) -> Result<()> {
    if record.kind == "guidance"
        && !super::checks::guidance_target_supported(record.target.as_deref(), &record.claim_scope)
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
    if super::library::OPERATIONS.contains(&change.operation.as_str()) {
        super::library::undo(tx, &change).await?;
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
    if REJECTION_REASONS.contains(&reason) {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "a rejection reason is one of {}",
            REJECTION_REASONS.join(", ")
        )))
    }
}

/// Rejects proposal `id` for `reason` (wrong, unclear or not now); records it proposed are
/// kept as rejected.
pub async fn reject(pool: &SqlitePool, id: &str, reason: &str) -> Result<DreamChange> {
    valid_reason(reason)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let change = pending(&mut tx, id).await?;
    reject_in(&mut tx, &change, reason, "operator").await?;
    let rejected = change_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(rejected)
}

async fn reject_in(
    tx: &mut Transaction<'_, Sqlite>,
    change: &DreamChange,
    reason: &str,
    by: &str,
) -> Result<()> {
    for record in created_by(change) {
        sqlx::query(
            "UPDATE derived_records SET status='rejected', updated_at=?2 \
             WHERE id=?1 AND status IN ('waiting','proposed')",
        )
        .bind(record)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut **tx)
        .await?;
    }
    decide(tx, &change.id, "rejected", Some(reason), by).await
}

/// Rejects as "not now" the scope's proposals that waited longer than `hours`.
pub(crate) async fn expire(pool: &SqlitePool, scope: &DreamScope, hours: u32) -> Result<()> {
    let cutoff = Utc::now() - chrono::Duration::hours(i64::from(hours));
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let proposals: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE scope=?1 AND status='proposed'"
    ))
    .bind(scope.as_str())
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(map_change)
    .collect::<Result<_>>()?;
    for change in proposals {
        let created = chrono::DateTime::parse_from_rfc3339(&change.created_at)
            .map_err(|error| AppError::Agent(format!("change time: {error}")))?;
        if created <= cutoff {
            reject_in(&mut tx, &change, "not_now", "expiry").await?;
        }
    }
    tx.commit().await?;
    Ok(())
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
/// `records` in `scope`: its change id and when it was decided.
pub(crate) async fn turned_down_edit(
    pool: &SqlitePool,
    scope: &DreamScope,
    operation: &str,
    records: &[String],
) -> Result<Option<(String, chrono::DateTime<Utc>)>> {
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE scope=?1 AND operation=?2 \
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
        let edited = if matches!(operation, "retire" | "return") {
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
    by: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE dream_changes SET status=?2, reason=COALESCE(?3, reason), decided_at=?4, \
         decided_by=?5 WHERE id=?1",
    )
    .bind(id)
    .bind(status)
    .bind(reason)
    .bind(Utc::now().to_rfc3339())
    .bind(by)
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

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
