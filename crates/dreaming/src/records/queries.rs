use std::collections::HashSet;

use serde_json::json;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::checks;

use super::{
    map_change, map_record, DerivedRecord, DreamChange, RegressionCase, CHANGE_COLUMNS,
    RECORD_COLUMNS,
};

pub(crate) use rushdino_agent::memory::derived_records::ELIGIBLE_TEAM;

/// Records that are not rejected, dropped or replaced: what a dream builds on, including
/// records currently staged in `proposed` while waiting for their target bot to sleep.
pub(crate) async fn current(pool: &SqlitePool) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE (status IN ('waiting','active') \
            OR (status = 'proposed' AND EXISTS ( \
                SELECT 1 FROM dream_changes c \
                WHERE c.record_id = derived_records.id \
                  AND c.status = 'proposed' \
                  AND c.gate = 'auto' \
                  AND c.gate_reason = ?1 \
            ))) AND ({ELIGIBLE_TEAM} OR (kind='guidance' AND target='team' \
                AND status='waiting' AND claim_scope='global' AND memory_scope='general' \
                AND json_array_length(evidence_json)>0 \
                AND NOT EXISTS (SELECT 1 FROM json_each(derived_records.evidence_json) e \
                    WHERE NOT EXISTS (SELECT 1 FROM shareable_observations s WHERE s.id=e.value)) \
                AND EXISTS (SELECT 1 FROM dream_changes c WHERE c.record_id=derived_records.id \
                    AND c.operation='add' AND c.status='waiting' \
                    AND json_extract(c.detail_json,'$.teamCandidate')=1))) \
         ORDER BY created_at, id"
    ))
    .bind(crate::idle_gate::STAGED_GATE_REASON)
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
    .bind(crate::idle_gate::STAGED_GATE_REASON)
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

/// Active Guidance, by target then age: what Main's next Epoch carries.
pub(crate) async fn active_guidance(pool: &SqlitePool) -> Result<Vec<DerivedRecord>> {
    sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE kind='guidance' AND status='active' AND {ELIGIBLE_TEAM} \
         ORDER BY target, created_at, id"
    ))
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_record)
    .collect()
}

/// Whether an active item's suite is missing or was run under an outdated bot route.
pub(crate) async fn stale_regressions(
    pool: &SqlitePool,
    routes: &super::super::routing::DreamRoutes<'_>,
) -> Result<bool> {
    let items = active_guidance(pool).await?;
    for item in items {
        let cases = cases(pool, &item.id).await?;
        let Some(newest) = cases.last() else { continue };
        let targets = super::super::comprehend::regression_targets(
            pool,
            item.target.as_deref(),
            &item.evidence,
        )
        .await?;
        for target in targets {
            let bot_id =
                super::super::idle_gate::target_bot_id_for(Some(&target), routes.main_id());
            let Ok(route) = routes.get(bot_id) else {
                return Ok(true);
            };
            let latest = cases
                .iter()
                .rev()
                .find(|case| case.bot_id == bot_id && case.change_id == newest.change_id);
            if latest.is_none_or(|case| case.model != route.choice.model) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The most recently retired Guidance item of `issue`, compared normalized.
pub(crate) async fn retired_of_issue(
    pool: &SqlitePool,
    issue: &str,
    target: &str,
) -> Result<Option<DerivedRecord>> {
    let retired: Vec<DerivedRecord> = sqlx::query(&format!(
        "SELECT {RECORD_COLUMNS} FROM derived_records \
         WHERE kind='guidance' AND status='retired' AND COALESCE(target,'main')=?1 \
         AND {ELIGIBLE_TEAM} ORDER BY updated_at DESC, id"
    ))
    .bind(target)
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
        "SELECT change_id, episode, applies, model, passed, created_at, bot_id FROM dream_regression_cases \
         WHERE record_id=?1 ORDER BY created_at, rowid",
    )
    .bind(record_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| {
        Ok(RegressionCase {
            change_id: row.try_get("change_id")?,
            bot_id: row.try_get("bot_id")?,
            episode: row.try_get("episode")?,
            applies: row.try_get("applies")?,
            model: row.try_get("model")?,
            passed: row.try_get("passed")?,
            created_at: row.try_get("created_at")?,
        })
    })
    .collect()
}
