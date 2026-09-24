//! Admit idempotent reservations against the Work's immutable limits.
pub(super) use super::budget_accounting::summary_tx;
pub(super) use super::budget_settlement::settle;
use super::{
    budget_accounting::*, events, now, stamp, BudgetReservation, ReservationRequest, StoreError,
};
use rushdino_common::PilotBudget;
use serde_json::json;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

pub(super) async fn reserve(
    pool: &SqlitePool,
    owner: &str,
    work_id: &str,
    request: &ReservationRequest,
) -> Result<BudgetReservation, StoreError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let result = reserve_tx(&mut tx, owner, work_id, request).await?;
    tx.commit().await?;
    Ok(result)
}

pub(super) async fn reserve_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work_id: &str,
    request: &ReservationRequest,
) -> Result<BudgetReservation, StoreError> {
    let request_cost = request
        .estimated_cost_usd
        .map(dollars_to_micros_ceil)
        .transpose()?;
    validate_request(request, request_cost)?;
    let work = sqlx::query(
        "SELECT budget_limits_json, deadline_at, state FROM orchestration_works \
         WHERE owner_id = ? AND work_id = ?",
    )
    .bind(owner)
    .bind(work_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(StoreError::NotFound)?;
    let budget: PilotBudget =
        super::decode(work.try_get("budget_limits_json")?, "budget snapshot")?;
    let work_deadline = parse_date(&work.try_get::<String, _>("deadline_at")?)?;
    let state: String = work.try_get("state")?;
    let reservation_deadline = normalize_millis(request.deadline.min(work_deadline))?;

    if let Some(existing) = sqlx::query(&format!("{RESERVATIONS} AND reservation_id = ?"))
        .bind(owner)
        .bind(work_id)
        .bind(&request.reservation_id)
        .fetch_optional(&mut **tx)
        .await?
    {
        let estimated_cost: Option<i64> = existing.try_get("estimated_cost_micro_usd")?;
        let reservation = map_reservation(existing)?;
        let same = reservation.kind == request.kind
            && reservation.planning == request.planning
            && reservation.tokens_reserved == request.tokens
            && estimated_cost == request_cost
            && reservation.process_slots == request.process_slots
            && reservation.deadline == reservation_deadline;
        if !same {
            return Err(StoreError::conflict("reservation_content_conflict"));
        }
        return Ok(reservation);
    }

    if matches!(
        state.as_str(),
        "completed" | "failed" | "cancelled" | "unknown" | "cancelling"
    ) {
        return Err(StoreError::conflict("work_terminal"));
    }
    if reservation_deadline <= now() || work_deadline <= now() {
        return Err(StoreError::budget("deadline_expired"));
    }

    let existing_rows = sqlx::query(RESERVATIONS)
        .bind(owner)
        .bind(work_id)
        .fetch_all(&mut **tx)
        .await?;
    let accounted = account(&existing_rows)?;
    let attempts = u64::try_from(existing_rows.len()).unwrap_or(u64::MAX);
    if attempts >= u64::from(budget.max_attempts) {
        return Err(StoreError::budget("attempt_limit_reached"));
    }
    if request.planning && accounted.planning_attempts >= u64::from(budget.max_planning_attempts) {
        return Err(StoreError::budget("planning_attempt_limit_reached"));
    }
    if accounted
        .tokens_conservatively_used
        .checked_add(request.tokens)
        .is_none_or(|total| total > budget.max_tokens)
    {
        return Err(StoreError::budget("token_limit_reached"));
    }
    if accounted
        .processes_active
        .checked_add(u64::from(request.process_slots))
        .is_none_or(|total| total > u64::from(budget.max_active_processes))
    {
        return Err(StoreError::budget("active_process_limit_reached"));
    }

    let budget_cost = budget
        .max_cost_usd
        .map(dollars_to_micros_floor)
        .transpose()?;
    if let Some(limit) = budget_cost {
        if accounted.cost_cap_blocked_unknown {
            return Err(StoreError::budget("cost_usage_unknown"));
        }
        let estimate =
            request_cost.ok_or_else(|| StoreError::budget("cost_reservation_required"))?;
        if accounted
            .cost_conservatively_used_micro_usd
            .checked_add(estimate)
            .is_none_or(|total| total > limit)
        {
            return Err(StoreError::budget("cost_limit_reached"));
        }
    }

    let created_at = stamp(now());
    let deadline_at = stamp(reservation_deadline);
    sqlx::query(
        "INSERT INTO orchestration_budget_ledger \
         (owner_id, work_id, reservation_id, kind, planning, tokens_reserved, \
          estimated_cost_micro_usd, process_slots, deadline_at, status, launched, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'reserved', NULL, ?, ?)",
    )
    .bind(owner)
    .bind(work_id)
    .bind(&request.reservation_id)
    .bind(&request.kind)
    .bind(i64::from(request.planning))
    .bind(i64::try_from(request.tokens).map_err(|_| StoreError::invalid("invalid_reservation"))?)
    .bind(request_cost)
    .bind(i64::from(request.process_slots))
    .bind(&deadline_at)
    .bind(&created_at)
    .bind(&created_at)
    .execute(&mut **tx)
    .await?;

    let reservation = BudgetReservation {
        reservation_id: request.reservation_id.clone(),
        kind: request.kind.clone(),
        status: "reserved".into(),
        planning: request.planning,
        tokens_reserved: request.tokens,
        estimated_cost_usd: request_cost.map(micros_to_dollars),
        process_slots: request.process_slots,
        deadline: reservation_deadline,
        launched: None,
        actual_tokens: None,
        actual_cost_usd: None,
    };
    events::bump_work(
        tx,
        owner,
        work_id,
        "budget_reserved",
        &json!({"reservationId": request.reservation_id, "kind": request.kind, "planning": request.planning}),
        &created_at,
    )
    .await?;
    Ok(reservation)
}

fn validate_request(
    request: &ReservationRequest,
    cost_micro: Option<i64>,
) -> Result<(), StoreError> {
    if request.reservation_id.is_empty()
        || request.reservation_id.len() > 128
        || !request
            .reservation_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        || request.kind.is_empty()
        || request.kind.len() > 64
        || !request
            .kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        || request.tokens > i64::MAX as u64
        || cost_micro.is_some_and(|value| value < 0)
    {
        return Err(StoreError::invalid("invalid_reservation"));
    }
    Ok(())
}
