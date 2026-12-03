use std::collections::HashSet;

use serde_json::json;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::dreaming::checks;

use super::{
    map_change, map_record, DerivedRecord, DreamChange, RegressionCase, CHANGE_COLUMNS,
    RECORD_COLUMNS,
};

/// Records that are not rejected, dropped or replaced: what a dream builds on, including
/// records currently staged in `proposed` while waiting for their target bot to sleep.
pub(crate) async fn current(pool: &SqlitePool) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE status IN ('waiting','active') \
            OR (status = 'proposed' AND EXISTS ( \
                SELECT 1 FROM dream_changes c \
                WHERE c.record_id = derived_records.id \
                  AND c.status = 'proposed' \
                  AND c.gate = 'auto' \
                  AND c.gate_reason = ?1 \
            )) \
         ORDER BY created_at, id"
    ))
    .bind(crate::dreaming::idle_gate::STAGED_GATE_REASON)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The key of an edit: its operation and each record it edits or joins, with the version it
/// was proposed on (none for a logged conflict).
pub(crate) type EditKey = (String, Vec<(String, Option<i64>)>);

/// The keys of logged conflicts and idle-staged changes: what a dream must not propose again.
pub(crate) async fn pending_edits(pool: &SqlitePool) -> Result<HashSet<EditKey>> {
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes \
         WHERE (operation IN ('rephrase','retire','reclassify','merge','split','flag_conflict') \
           AND status='logged') \
          OR (status='proposed' AND gate='auto' AND gate_reason=?1)"
    ))
    .bind(crate::dreaming::idle_gate::STAGED_GATE_REASON)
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
    after: i64,
) -> Result<HashSet<EditKey>> {
    let changes: Vec<DreamChange> = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS} FROM dream_changes WHERE status='applied' \
         AND undone_at IS NULL AND json_extract(detail_json,'$.batchThrough') > ?1"
    ))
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

/// Active Guidance, by target then age: what Main's next Epoch carries.
pub(crate) async fn active_guidance(pool: &SqlitePool) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE kind='guidance' AND status='active' \
         ORDER BY target, created_at, id"
    ))
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// Guidance for a shared prompt recipient. Named targets are delivered only where
/// that recipient is known, never through a shared prompt.
pub(crate) async fn global_guidance_section(pool: &SqlitePool, target: &str) -> Result<String> {
    let texts: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM derived_records \
         WHERE kind='guidance' AND status='active' AND target = ?1 \
         ORDER BY created_at, id",
    )
    .bind(target)
    .fetch_all(pool)
    .await?;
    Ok(guidance_section(texts.iter().map(String::as_str)))
}

/// Freezes named-agent Guidance into only the matching agent's prompt.
pub(crate) async fn agent_guidance_section(
    pool: &SqlitePool,
    agent_name: &str,
    include_team: bool,
) -> Result<String> {
    let target = format!("agent:{agent_name}");
    let texts: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM derived_records \
         WHERE kind='guidance' AND status='active' \
           AND (target = ?1 OR (?2 AND target = 'team')) \
         ORDER BY target, created_at, id",
    )
    .bind(target)
    .bind(include_team)
    .fetch_all(pool)
    .await?;
    Ok(guidance_section(texts.iter().map(String::as_str)))
}

/// Whether an active Guidance item was last tested under a model other than
/// `model`, so its regression suite must rerun.
pub(crate) async fn stale_regressions(pool: &SqlitePool, model: &str) -> Result<bool> {
    let stale: i64 = sqlx::query_scalar(
        "SELECT EXISTS( \
            SELECT 1 FROM derived_records r \
            WHERE r.kind='guidance' AND r.status='active' \
              AND ( \
                  SELECT c.model FROM dream_regression_cases c \
                  WHERE c.record_id = r.id \
                  ORDER BY c.created_at DESC, c.rowid DESC \
                  LIMIT 1 \
              ) <> ?1 \
         )",
    )
    .bind(model)
    .fetch_one(pool)
    .await?;
    Ok(stale != 0)
}

/// The most recently retired Guidance item of `issue`, compared normalized.
pub(crate) async fn retired_of_issue(
    pool: &SqlitePool,
    issue: &str,
) -> Result<Option<DerivedRecord>> {
    let retired: Vec<DerivedRecord> = sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE kind='guidance' AND status='retired' ORDER BY updated_at DESC, id"
    ))
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect::<Result<_>>()?;
    let issue = checks::normalize(issue);
    Ok(retired.into_iter().find(|record| {
        record
            .issue
            .as_deref()
            .is_some_and(|other| checks::normalize(other) == issue)
    }))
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

/// Active Memory records in `scopes` matching `query` via SQLite FTS5 BM25 ranking (then
/// newest), at most `limit`.
pub(crate) async fn search_memory(
    pool: &SqlitePool,
    query: &str,
    limit: usize,
    scopes: &[String],
) -> Result<Vec<DerivedRecord>> {
    if limit == 0 || scopes.is_empty() {
        return Ok(Vec::new());
    }
    let Some(match_expression) = build_fts5_match_expression(query) else {
        return Ok(Vec::new());
    };
    let sql = format!(
        "SELECT {} FROM derived_records_fts f \
         JOIN derived_records r ON f.rowid = r.rowid \
         WHERE derived_records_fts MATCH ?1 \
           AND r.kind = 'memory' \
           AND r.status = 'active' \
           AND r.memory_scope IN ({}) \
         ORDER BY bm25(derived_records_fts) ASC, r.updated_at DESC, r.id ASC \
         LIMIT ?2",
        record_columns_with_alias("r"),
        crate::memory_scope::placeholders(3, scopes.len())
    );
    let mut select = sqlx::query(&sql)
        .bind(&match_expression)
        .bind(i64::try_from(limit).unwrap_or(i64::MAX));
    for scope in scopes {
        select = select.bind(scope);
    }
    select
        .fetch_all(pool)
        .await?
        .iter()
        .map(map_record)
        .collect()
}

fn record_columns_with_alias(alias: &str) -> String {
    RECORD_COLUMNS
        .split(',')
        .map(|col| format!("{alias}.{}", col.trim()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn build_fts5_match_expression(query: &str) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut terms = Vec::new();
    for term in query
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.chars().count() > 1)
    {
        if seen.insert(term.to_owned()) {
            terms.push(format!("\"{term}\"*"));
            if terms.len() >= 32 {
                break;
            }
        }
    }
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// Records, oldest first, without the deleted ones.
pub async fn list(pool: &SqlitePool) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE status<>'deleted' \
         ORDER BY created_at, id"
    ))
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// The journal of dream changes, newest first.
pub async fn journal(pool: &SqlitePool, limit: i64) -> Result<Vec<DreamChange>> {
    let rows = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS}, \
         (SELECT target FROM derived_records WHERE id=dream_changes.record_id) AS record_target, \
         (SELECT claim_scope FROM derived_records WHERE id=dream_changes.record_id AND kind='guidance' \
          AND status IN ('active','waiting')) AS guidance_scope \
         FROM dream_changes ORDER BY created_at DESC, rowid DESC LIMIT ?1"
    ))
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter().map(|row| {
        let mut change = map_change(row)?;
        let target: Option<String> = row.try_get("record_target")?;
        let claim_scope: Option<String> = row.try_get("guidance_scope")?;
        if let Some(detail) = change.detail.as_object_mut().filter(|_| claim_scope.is_some() && !checks::guidance_target_supported(target.as_deref())) {
            detail.insert("deliveryWarning".to_owned(), json!(format!(
                "Guidance target {} cannot be newly applied until its delivery and evaluation are supported", target.as_deref().unwrap_or("<missing>")
            )));
        }
        Ok(change)
    }).collect()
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
