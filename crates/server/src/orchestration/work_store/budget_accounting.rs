//! Conservative resource totals and persisted usage conversion.
use super::{BudgetReservation, StoreError};
use chrono::{DateTime, Utc};
use rushdino_common::PilotBudget;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, Sqlite, Transaction};
pub(super) const RESERVATIONS: &str = "SELECT reservation_id, kind, planning, tokens_reserved, estimated_cost_micro_usd, process_slots, deadline_at, status, launched, actual_tokens, actual_cost_micro_usd FROM orchestration_budget_ledger WHERE owner_id = ? AND work_id = ?";

pub(super) async fn summary_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work_id: &str,
    budget: &PilotBudget,
) -> Result<Value, StoreError> {
    let rows = sqlx::query(RESERVATIONS)
        .bind(owner)
        .bind(work_id)
        .fetch_all(&mut **tx)
        .await?;
    let accounted = account(&rows)?;
    Ok(summary_value(budget, accounted))
}

fn summary_value(budget: &PilotBudget, accounted: Accounting) -> Value {
    json!({
        "limits": budget,
        "attemptsConsumed": accounted.attempts,
        "planningAttemptsConsumed": accounted.planning_attempts,
        "activeProcesses": accounted.processes_active,
        "tokensUsedKnown": accounted.tokens_actual,
        "tokensReserved": accounted.tokens_held,
        "tokensUnknown": accounted.tokens_unknown,
        "costUsdUsedKnown": micros_to_dollars(accounted.cost_actual_micro_usd),
        "costUsdReserved": micros_to_dollars(accounted.cost_held_micro_usd),
        "costUnknown": accounted.cost_unknown,
    })
}

#[derive(Default)]
pub(super) struct Accounting {
    pub(super) attempts: u64,
    pub(super) planning_attempts: u64,
    pub(super) processes_active: u64,
    pub(super) tokens_actual: u64,
    pub(super) tokens_held: u64,
    pub(super) tokens_conservatively_used: u64,
    pub(super) tokens_unknown: bool,
    pub(super) cost_actual_micro_usd: i64,
    pub(super) cost_held_micro_usd: i64,
    pub(super) cost_conservatively_used_micro_usd: i64,
    pub(super) cost_unknown: bool,
    pub(super) cost_cap_blocked_unknown: bool,
}

pub(super) fn account(rows: &[SqliteRow]) -> Result<Accounting, StoreError> {
    let attempts = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    let mut result = Accounting {
        attempts,
        ..Accounting::default()
    };
    for row in rows {
        let planning: i64 = row.try_get("planning")?;
        let status: String = row.try_get("status")?;
        let tokens: u64 = from_nonnegative(
            row.try_get::<i64, _>("tokens_reserved")?,
            "token reservation",
        )?;
        let estimated_cost: Option<i64> = row.try_get("estimated_cost_micro_usd")?;
        let processes: u64 = from_nonnegative(
            row.try_get::<i64, _>("process_slots")?,
            "process reservation",
        )?;
        let actual_tokens: Option<i64> = row.try_get("actual_tokens")?;
        let actual_cost: Option<i64> = row.try_get("actual_cost_micro_usd")?;
        if planning != 0 {
            result.planning_attempts = result.planning_attempts.saturating_add(1);
        }
        match status.as_str() {
            "reserved" | "unknown" => {
                result.processes_active = result.processes_active.saturating_add(processes);
                let observed_tokens = actual_tokens
                    .map(|value| from_nonnegative(value, "token usage"))
                    .transpose()?
                    .unwrap_or(0);
                result.tokens_held = result
                    .tokens_held
                    .saturating_add(tokens.max(observed_tokens));
                result.tokens_conservatively_used = result
                    .tokens_conservatively_used
                    .saturating_add(tokens.max(observed_tokens));
                result.tokens_unknown = true;
                let estimate = estimated_cost.unwrap_or(0);
                result.cost_held_micro_usd = result
                    .cost_held_micro_usd
                    .saturating_add(estimate.max(actual_cost.unwrap_or(0)));
                result.cost_conservatively_used_micro_usd = result
                    .cost_conservatively_used_micro_usd
                    .saturating_add(estimate.max(actual_cost.unwrap_or(0)));
                result.cost_unknown = true;
                result.cost_cap_blocked_unknown |= status == "unknown";
            }
            "completed" => {
                match actual_tokens {
                    Some(value) => {
                        let value = from_nonnegative(value, "token usage")?;
                        result.tokens_actual = result.tokens_actual.saturating_add(value);
                        result.tokens_conservatively_used =
                            result.tokens_conservatively_used.saturating_add(value);
                    }
                    None => {
                        result.tokens_unknown = true;
                        result.tokens_held = result.tokens_held.saturating_add(tokens);
                        result.tokens_conservatively_used =
                            result.tokens_conservatively_used.saturating_add(tokens);
                    }
                }
                match actual_cost {
                    Some(value) => {
                        let value = nonnegative_i64(value, "cost usage")?;
                        result.cost_actual_micro_usd =
                            result.cost_actual_micro_usd.saturating_add(value);
                        result.cost_conservatively_used_micro_usd = result
                            .cost_conservatively_used_micro_usd
                            .saturating_add(value);
                    }
                    None => {
                        result.cost_unknown = true;
                        result.cost_cap_blocked_unknown = true;
                        result.cost_held_micro_usd = result
                            .cost_held_micro_usd
                            .saturating_add(estimated_cost.unwrap_or(0));
                        result.cost_conservatively_used_micro_usd = result
                            .cost_conservatively_used_micro_usd
                            .saturating_add(estimated_cost.unwrap_or(0));
                    }
                }
            }
            "released" => {}
            _ => return Err(StoreError::Corrupt("reservation status")),
        }
    }
    Ok(result)
}

pub(super) fn map_reservation(row: SqliteRow) -> Result<BudgetReservation, StoreError> {
    let cost: Option<i64> = row.try_get("estimated_cost_micro_usd")?;
    let actual_cost: Option<i64> = row.try_get("actual_cost_micro_usd")?;
    Ok(BudgetReservation {
        reservation_id: row.try_get("reservation_id")?,
        kind: row.try_get("kind")?,
        status: row.try_get("status")?,
        planning: row.try_get::<i64, _>("planning")? != 0,
        tokens_reserved: from_nonnegative(row.try_get("tokens_reserved")?, "token reservation")?,
        estimated_cost_usd: cost.map(micros_to_dollars),
        process_slots: u32::try_from(row.try_get::<i64, _>("process_slots")?)
            .map_err(|_| StoreError::Corrupt("process reservation"))?,
        deadline: parse_date(&row.try_get::<String, _>("deadline_at")?)?,
        launched: row
            .try_get::<Option<i64>, _>("launched")?
            .map(|value| value != 0),
        actual_tokens: row
            .try_get::<Option<i64>, _>("actual_tokens")?
            .map(|value| from_nonnegative(value, "token usage"))
            .transpose()?,
        actual_cost_usd: actual_cost.map(micros_to_dollars),
    })
}

pub(super) fn parse_date(value: &str) -> Result<DateTime<Utc>, StoreError> {
    DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Utc))
        .map_err(|_| StoreError::Corrupt("deadline"))
}

pub(super) fn normalize_millis(value: DateTime<Utc>) -> Result<DateTime<Utc>, StoreError> {
    DateTime::<Utc>::from_timestamp_millis(value.timestamp_millis())
        .ok_or_else(|| StoreError::invalid("invalid_reservation_deadline"))
}

pub(super) fn merge_usage<T: Copy + PartialEq>(
    recorded: Option<T>,
    reported: Option<T>,
) -> Result<Option<T>, StoreError> {
    match (recorded, reported) {
        (Some(existing), Some(incoming)) if existing != incoming => {
            Err(StoreError::conflict("settlement_content_conflict"))
        }
        (Some(existing), _) => Ok(Some(existing)),
        (None, reported) => Ok(reported),
    }
}

pub(super) fn from_nonnegative(value: i64, field: &'static str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::Corrupt(field))
}

pub(super) fn nonnegative_i64(value: i64, field: &'static str) -> Result<i64, StoreError> {
    if value < 0 {
        Err(StoreError::Corrupt(field))
    } else {
        Ok(value)
    }
}

pub(super) fn dollars_to_micros_ceil(value: f64) -> Result<i64, StoreError> {
    if !value.is_finite() || value < 0.0 || value > (i64::MAX as f64 / 1_000_000.0) {
        return Err(StoreError::invalid("invalid_cost"));
    }
    let micros = (value * 1_000_000.0).ceil();
    if micros > i64::MAX as f64 {
        return Err(StoreError::invalid("invalid_cost"));
    }
    Ok(micros as i64)
}

pub(super) fn dollars_to_micros_floor(value: f64) -> Result<i64, StoreError> {
    if !value.is_finite() || value <= 0.0 || value > (i64::MAX as f64 / 1_000_000.0) {
        return Err(StoreError::invalid("invalid_budget"));
    }
    let micros = (value * 1_000_000.0).floor();
    if micros > i64::MAX as f64 {
        return Err(StoreError::invalid("invalid_budget"));
    }
    Ok(micros as i64)
}

pub(super) fn micros_to_dollars(value: i64) -> f64 {
    value as f64 / 1_000_000.0
}
