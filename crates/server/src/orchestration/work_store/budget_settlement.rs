//! Resolve held resources only from trusted completion/no-launch evidence.
use super::{
    budget_accounting::*, events, now, stamp, BudgetReservation, ReservationSettlement, StoreError,
};
use serde_json::json;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

pub(super) async fn settle(
    pool: &SqlitePool,
    owner: &str,
    work_id: &str,
    reservation_id: &str,
    settlement: ReservationSettlement,
) -> Result<BudgetReservation, StoreError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let result = settle_tx(&mut tx, owner, work_id, reservation_id, settlement).await?;
    tx.commit().await?;
    Ok(result)
}

pub(super) async fn settle_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work_id: &str,
    reservation_id: &str,
    settlement: ReservationSettlement,
) -> Result<BudgetReservation, StoreError> {
    let row = sqlx::query(&format!("{RESERVATIONS} AND reservation_id = ?"))
        .bind(owner)
        .bind(work_id)
        .bind(reservation_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(StoreError::NotFound)?;
    let stored_actual_cost: Option<i64> = row.try_get("actual_cost_micro_usd")?;
    let mut current = map_reservation(row)?;

    let (status, launched, actual_tokens, actual_cost, event_type, payload) = match settlement {
        ReservationSettlement::Unknown => {
            if current.status == "unknown" {
                return Ok(current);
            }
            if current.status != "reserved" {
                return Err(StoreError::conflict("reservation_already_settled"));
            }
            (
                "unknown",
                None,
                None,
                None,
                "budget_usage_unknown",
                json!({"reservationId": reservation_id, "status": "unknown"}),
            )
        }
        ReservationSettlement::NoLaunch { proof: _proof } => {
            if current.status == "released" {
                return Ok(current);
            }
            if !matches!(current.status.as_str(), "reserved" | "unknown") {
                return Err(StoreError::conflict("reservation_already_settled"));
            }
            (
                "released",
                Some(false),
                Some(0),
                Some(0),
                "budget_reservation_released",
                json!({"reservationId": reservation_id, "status": "released", "proof": _proof}),
            )
        }
        ReservationSettlement::Finished {
            actual_tokens,
            actual_cost_usd,
        } => {
            if actual_tokens.is_some_and(|value| value > i64::MAX as u64) {
                return Err(StoreError::invalid("invalid_usage"));
            }
            let incoming_cost = actual_cost_usd.map(dollars_to_micros_ceil).transpose()?;
            if current.status == "completed" {
                let merged_tokens = merge_usage(current.actual_tokens, actual_tokens)?;
                let merged_cost = merge_usage(stored_actual_cost, incoming_cost)?;
                if merged_tokens == current.actual_tokens && merged_cost == stored_actual_cost {
                    return Ok(current);
                }
                (
                    "completed",
                    Some(true),
                    merged_tokens,
                    merged_cost,
                    "budget_usage_reconciled",
                    json!({"reservationId": reservation_id, "status": "completed", "actualTokensKnown": merged_tokens.is_some(), "actualCostKnown": merged_cost.is_some()}),
                )
            } else {
                if !matches!(current.status.as_str(), "reserved" | "unknown") {
                    return Err(StoreError::conflict("reservation_already_settled"));
                }
                (
                    "completed",
                    Some(true),
                    actual_tokens,
                    incoming_cost,
                    "budget_reservation_settled",
                    json!({"reservationId": reservation_id, "status": "completed", "actualTokensKnown": actual_tokens.is_some(), "actualCostKnown": incoming_cost.is_some()}),
                )
            }
        }
    };

    let updated_at = stamp(now());
    sqlx::query(
        "UPDATE orchestration_budget_ledger \
         SET status = ?, launched = ?, actual_tokens = ?, actual_cost_micro_usd = ?, \
             usage_recorded_at = ?, updated_at = ? \
         WHERE owner_id = ? AND work_id = ? AND reservation_id = ?",
    )
    .bind(status)
    .bind(launched.map(|value| if value { 1_i64 } else { 0_i64 }))
    .bind(actual_tokens.map(|value| i64::try_from(value).unwrap_or(i64::MAX)))
    .bind(actual_cost)
    .bind((actual_tokens.is_some() || actual_cost.is_some()).then_some(updated_at.as_str()))
    .bind(&updated_at)
    .bind(owner)
    .bind(work_id)
    .bind(reservation_id)
    .execute(&mut **tx)
    .await?;

    events::bump_work(tx, owner, work_id, event_type, &payload, &updated_at).await?;
    current.status = status.into();
    current.launched = launched;
    current.actual_tokens = actual_tokens;
    current.actual_cost_usd = actual_cost.map(micros_to_dollars);
    Ok(current)
}
