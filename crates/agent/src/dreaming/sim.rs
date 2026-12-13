//! Self-Improvement Memory (SIM) ledger for continual Dreaming across model changes
//! and to avoid repeating previously reverted or rejected mutations.

use std::collections::HashSet;

use chrono::Utc;
use rushdino_common::Result;
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SimEntry {
    pub id: String,
    pub dream_id: Option<String>,
    pub change_id: Option<String>,
    pub proposal_id: Option<String>,
    pub record_id: Option<String>,
    pub issue_key: String,
    pub target_scope: String,
    pub target_model: String,
    pub edit_diff: String,
    pub rationale: String,
    pub predicted_effect: String,
    pub observed_effect: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

pub(crate) struct NewSimEntry<'a> {
    pub dream_id: Option<&'a str>,
    pub change_id: Option<&'a str>,
    pub proposal_id: Option<&'a str>,
    pub record_id: Option<&'a str>,
    pub issue_key: &'a str,
    pub target_scope: &'a str,
    pub target_model: &'a str,
    pub edit_diff: &'a str,
    pub rationale: &'a str,
    pub predicted_effect: &'a str,
    pub status: &'a str,
}

const COLUMNS: &str = "id, dream_id, change_id, proposal_id, record_id, issue_key, target_scope, \
                       target_model, edit_diff, rationale, predicted_effect, observed_effect, \
                       status, created_at, updated_at";

fn map_entry(row: &SqliteRow) -> Result<SimEntry> {
    Ok(SimEntry {
        id: row.try_get("id")?,
        dream_id: row.try_get("dream_id")?,
        change_id: row.try_get("change_id")?,
        proposal_id: row.try_get("proposal_id")?,
        record_id: row.try_get("record_id")?,
        issue_key: row.try_get("issue_key")?,
        target_scope: row.try_get("target_scope")?,
        target_model: row.try_get("target_model")?,
        edit_diff: row.try_get("edit_diff")?,
        rationale: row.try_get("rationale")?,
        predicted_effect: row.try_get("predicted_effect")?,
        observed_effect: row.try_get("observed_effect")?,
        status: row.try_get("status")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn target_scope_for_bot(bot_id: &str) -> String {
    if bot_id == crate::agent_manager::MAIN_BOT_SLUG {
        crate::agent_manager::MAIN_BOT_SLUG.to_owned()
    } else {
        format!("agent:{bot_id}")
    }
}

pub(crate) async fn record_in(
    tx: &mut Transaction<'_, Sqlite>,
    entry: &NewSimEntry<'_>,
) -> Result<String> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO dream_sim_entries (id, dream_id, change_id, proposal_id, record_id, \
         issue_key, target_scope, target_model, edit_diff, rationale, predicted_effect, \
         observed_effect, status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, ?12, ?13, ?13)",
    )
    .bind(&id)
    .bind(entry.dream_id)
    .bind(entry.change_id)
    .bind(entry.proposal_id)
    .bind(entry.record_id)
    .bind(entry.issue_key)
    .bind(entry.target_scope)
    .bind(entry.target_model)
    .bind(entry.edit_diff)
    .bind(entry.rationale)
    .bind(entry.predicted_effect)
    .bind(entry.status)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

pub(crate) async fn update_status_by_change_in(
    tx: &mut Transaction<'_, Sqlite>,
    change_id: &str,
    status: &str,
    observed_effect: Option<&str>,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE dream_sim_entries \
         SET status = ?2, \
             observed_effect = COALESCE(?3, observed_effect), \
             updated_at = ?4 \
         WHERE change_id = ?1",
    )
    .bind(change_id)
    .bind(status)
    .bind(observed_effect)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn update_observed_for_record(
    pool: &SqlitePool,
    record_id: &str,
    observed_effect: &str,
    new_status: Option<&str>,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE dream_sim_entries \
         SET observed_effect = ?2, \
             status = COALESCE(?3, status), \
             updated_at = ?4 \
         WHERE id = ( \
             SELECT id FROM dream_sim_entries \
             WHERE record_id = ?1 AND status IN ('applied', 'staged', 'stale_model') \
             ORDER BY created_at DESC, rowid DESC LIMIT 1 \
         )",
    )
    .bind(record_id)
    .bind(observed_effect)
    .bind(new_status)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Marks active/staged SIM entries for `bot_id` as `stale_model` when its model changes so
/// the next Dreamer cycle re-verifies guidance under the new model.
pub async fn mark_bot_model_changed(
    pool: &SqlitePool,
    bot_id: &str,
    new_model: &str,
) -> Result<usize> {
    let target_scope = if bot_id == rushdino_common::bot_identity::main_id(pool).await? {
        "main".to_owned()
    } else {
        target_scope_for_bot(bot_id)
    };
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let affected = sqlx::query(
        "UPDATE dream_sim_entries \
         SET status = 'stale_model', updated_at = ?3 \
         WHERE target_scope = ?1 \
           AND status IN ('applied', 'staged') \
           AND target_model <> ?2",
    )
    .bind(&target_scope)
    .bind(new_model)
    .bind(&now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(affected as usize)
}

pub(crate) async fn has_stale_model(pool: &SqlitePool) -> Result<bool> {
    let exists: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM dream_sim_entries WHERE status = 'stale_model')",
    )
    .fetch_one(pool)
    .await?;
    Ok(exists != 0)
}

pub(crate) async fn stale_record_ids(pool: &SqlitePool) -> Result<HashSet<String>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT record_id FROM dream_sim_entries \
         WHERE status = 'stale_model' AND record_id IS NOT NULL",
    )
    .fetch_all(pool)
    .await?;
    Ok(ids.into_iter().collect())
}

pub(crate) async fn resolve_stale_for_record_in(
    tx: &mut Transaction<'_, Sqlite>,
    record_id: &str,
    new_model: &str,
    passed: bool,
    observed: &str,
) -> Result<()> {
    let status = if passed { "applied" } else { "reverted" };
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE dream_sim_entries \
         SET status = ?2, \
             target_model = ?3, \
             observed_effect = ?4, \
             updated_at = ?5 \
         WHERE record_id = ?1 AND status = 'stale_model'",
    )
    .bind(record_id)
    .bind(status)
    .bind(new_model)
    .bind(observed)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn recent_failed_diff(
    pool: &SqlitePool,
    issue_key: &str,
    target_scope: &str,
    edit_diff: &str,
) -> Result<bool> {
    let candidate = super::checks::normalize(edit_diff);
    let past: Vec<String> = sqlx::query_scalar(
        "SELECT edit_diff FROM dream_sim_entries \
         WHERE lower(issue_key) = lower(?1) \
           AND target_scope = ?2 \
           AND status IN ('reverted', 'rejected')",
    )
    .bind(issue_key)
    .bind(target_scope)
    .fetch_all(pool)
    .await?;
    Ok(past
        .into_iter()
        .any(|diff| super::checks::normalize(&diff) == candidate))
}

pub(crate) async fn recent_for_prompt(pool: &SqlitePool, limit: i64) -> Result<Vec<SimEntry>> {
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM dream_sim_entries \
         WHERE status IN ('reverted', 'rejected', 'stale_model') \
         ORDER BY updated_at DESC, rowid DESC LIMIT ?1"
    ))
    .bind(limit.clamp(1, 50))
    .fetch_all(pool)
    .await?;
    rows.iter().map(map_entry).collect()
}

pub async fn list(
    pool: &SqlitePool,
    target_scope: Option<&str>,
    limit: i64,
) -> Result<Vec<SimEntry>> {
    let limit = limit.clamp(1, 500);
    let rows = if let Some(scope) = target_scope.map(str::trim).filter(|s| !s.is_empty()) {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM dream_sim_entries \
             WHERE target_scope = ?1 \
             ORDER BY created_at DESC, rowid DESC LIMIT ?2"
        ))
        .bind(scope)
        .bind(limit)
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query(&format!(
            "SELECT {COLUMNS} FROM dream_sim_entries \
             ORDER BY created_at DESC, rowid DESC LIMIT ?1"
        ))
        .bind(limit)
        .fetch_all(pool)
        .await?
    };
    rows.iter().map(map_entry).collect()
}

#[cfg(test)]
#[path = "sim_tests.rs"]
mod tests;
