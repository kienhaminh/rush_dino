use std::collections::HashSet;

use serde_json::json;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::dreaming::checks;

use super::{
    map_change, map_record, DerivedRecord, DreamChange, RegressionCase, CHANGE_COLUMNS,
    RECORD_COLUMNS,
};

// Team was formerly unsupported; only newly admitted, globally scoped records whose
// evidence still exists and is shareable may participate in planning or delivery.
const ELIGIBLE_TEAM: &str =
    "(kind<>'guidance' OR target IS NOT 'team' OR (team_delivery_eligible=1 \
    AND claim_scope='global' AND memory_scope='general' \
    AND json_array_length(evidence_json)>0 \
    AND NOT EXISTS (SELECT 1 FROM json_each(derived_records.evidence_json) e \
        WHERE NOT EXISTS (SELECT 1 FROM shareable_observations s WHERE s.id=e.value))))";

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

/// Guidance for a shared prompt recipient. Named targets are delivered only where
/// that recipient is known, never through a shared prompt.
pub(crate) async fn global_guidance_section(pool: &SqlitePool, target: &str) -> Result<String> {
    let texts: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT text FROM derived_records \
         WHERE kind='guidance' AND status='active' AND target = ?1 AND {ELIGIBLE_TEAM} \
         ORDER BY created_at, id"
    ))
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
    let texts: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT text FROM derived_records \
         WHERE kind='guidance' AND status='active' \
           AND (target = ?1 OR (?2 AND target = 'team')) AND {ELIGIBLE_TEAM} \
         ORDER BY target, created_at, id"
    ))
    .bind(target)
    .bind(include_team)
    .fetch_all(pool)
    .await?;
    Ok(guidance_section(texts.iter().map(String::as_str)))
}

/// Guidance carried by a work turn: team rules, plus the recipient's private rules
/// only on surfaces where those are permitted. Older unsupported team records are
/// deliberately excluded until admitted under the team delivery contract.
pub(crate) async fn prompt_guidance_section(
    pool: &SqlitePool,
    recipient: &str,
    include_personal: bool,
) -> Result<String> {
    let target = if recipient == "main" {
        "main".to_owned()
    } else {
        format!("agent:{recipient}")
    };
    let rows: Vec<(String, String)> = sqlx::query_as(&format!(
        "SELECT target, text FROM derived_records WHERE kind='guidance' AND status='active' \
         AND (target='team' OR (?2 AND target=?1)) AND {ELIGIBLE_TEAM} \
         ORDER BY (target='team') DESC, created_at, id"
    ))
    .bind(target)
    .bind(include_personal)
    .fetch_all(pool)
    .await?;
    let mut seen = HashSet::new();
    let mut team = Vec::new();
    let mut personal = Vec::new();
    for (target, text) in &rows {
        if seen.insert(checks::normalize(text)) {
            if target == "team" {
                team.push(format!("- {text}"));
            } else {
                personal.push(text.as_str());
            }
        }
    }
    let personal = guidance_section(personal);
    if team.is_empty() {
        return Ok(personal);
    }
    let mut shared = format!(
        "## Team guidance\nApply these shared working practices when their conditions hold, \
         within the current task and your tool permissions.\n\n{}",
        team.join("\n")
    );
    if !personal.is_empty() {
        shared.push_str("\n\n");
        shared.push_str(&personal);
    }
    Ok(shared)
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
            let bot_id = super::super::idle_gate::target_bot_id(Some(&target));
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
