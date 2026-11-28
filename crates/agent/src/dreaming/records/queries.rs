use std::collections::HashSet;

use serde_json::json;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::dreaming::{checks, DreamScope};

use super::{
    map_change, map_record, DerivedRecord, DreamChange, RegressionCase, CHANGE_COLUMNS,
    RECORD_COLUMNS,
};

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
pub(crate) async fn agent_guidance_section(
    pool: &SqlitePool,
    agent_name: &str,
    include_team: bool,
) -> Result<String> {
    let items = active_guidance(pool, &DreamScope::Global).await?;
    let target = format!("agent:{agent_name}");
    Ok(guidance_section(
        items
            .iter()
            .filter(|item| {
                item.target.as_deref() == Some(target.as_str())
                    || (include_team && item.target.as_deref() == Some("team"))
            })
            .map(|item| item.text.as_str()),
    ))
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

/// Active Memory records in `scopes` that share a word with `query`: most shared words first,
/// then newest; at most `limit`.
pub(crate) async fn search_memory(
    pool: &SqlitePool,
    query: &str,
    limit: usize,
    scopes: &[String],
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
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records WHERE kind='memory' AND status='active' \
         AND memory_scope IN ({}) ORDER BY updated_at DESC, id",
        crate::memory_scope::placeholders(1, scopes.len())
    );
    let mut select = sqlx::query(&sql);
    for scope in scopes {
        select = select.bind(scope);
    }
    let records = select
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
