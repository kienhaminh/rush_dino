//! Normalized 1:1 long-horizon goal metadata on `agent_loops`.
//!
//! Goals run through the single `agent_loops` scheduler and standard `turn.rs` / `run_turn.rs`
//! routine pipeline. `checks_done` advances strictly at dispatch time and cannot be reset or
//! bypassed by progress updates.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection, SqlitePool};

use super::schedule::format_utc;

pub const GOAL_STATUS_ACTIVE: &str = "active";
pub const GOAL_STATUS_COMPLETED: &str = "completed";
pub const GOAL_STATUS_BLOCKED: &str = "blocked";
pub const GOAL_STATUS_ABANDONED: &str = "abandoned";
#[cfg(test)]
pub(crate) const GOAL_STATUS_EXPIRED: &str = "expired";

pub const DEFAULT_GOAL_INTERVAL_SECS: i64 = 3600;
pub const DEFAULT_GOAL_MAX_CHECKS: i64 = 168;
pub const MAX_GOAL_CHECKS: i64 = 168;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLoopGoal {
    pub desired_outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_criteria: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    pub goal_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocker: Option<String>,
    pub checks_done: i64,
    pub max_checks: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentLoopGoalInput {
    /// Target outcome the bot should quietly verify or advance until met.
    pub desired_outcome: String,
    /// Concrete condition that proves the goal is done.
    #[serde(default)]
    pub completion_criteria: Option<String>,
    /// Initial concrete step to check on the first wake.
    #[serde(default)]
    pub next_step: Option<String>,
    /// Maximum number of scheduled checks before automatic expiry (1..=168, default 168).
    #[serde(default)]
    pub max_checks: Option<i64>,
    /// Optional RFC 3339 expiration timestamp with timezone.
    #[serde(default)]
    pub expires_at: Option<String>,
}

pub(super) struct ValidatedGoal {
    pub desired_outcome: String,
    pub completion_criteria: Option<String>,
    pub next_step: Option<String>,
    pub max_checks: i64,
    pub expires_at: Option<String>,
}

pub(super) fn validate_goal_input(
    input: &CreateAgentLoopGoalInput,
    now: DateTime<Utc>,
) -> Result<ValidatedGoal> {
    let desired_outcome = input.desired_outcome.trim();
    if desired_outcome.is_empty() {
        return Err(AppError::Validation(
            "goal.desiredOutcome is required".to_owned(),
        ));
    }
    let max_checks = input.max_checks.unwrap_or(DEFAULT_GOAL_MAX_CHECKS);
    if !(1..=MAX_GOAL_CHECKS).contains(&max_checks) {
        return Err(AppError::Validation(format!(
            "goal.maxChecks must be between 1 and {MAX_GOAL_CHECKS}"
        )));
    }
    let expires_at = match input
        .expires_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let parsed = DateTime::parse_from_rfc3339(raw)
                .map_err(|_| {
                    AppError::Validation(
                        "goal.expiresAt must be an RFC 3339 timestamp with timezone".to_owned(),
                    )
                })?
                .with_timezone(&Utc);
            if parsed <= now {
                return Err(AppError::Validation(
                    "goal.expiresAt must be in the future".to_owned(),
                ));
            }
            Some(format_utc(parsed))
        }
        None => None,
    };
    let opt = |s: &Option<String>| {
        s.as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    Ok(ValidatedGoal {
        desired_outcome: desired_outcome.to_owned(),
        completion_criteria: opt(&input.completion_criteria),
        next_step: opt(&input.next_step),
        max_checks,
        expires_at,
    })
}

fn map_goal_row(row: &sqlx::sqlite::SqliteRow) -> Result<(String, AgentLoopGoal)> {
    Ok((
        row.try_get("loop_id")?,
        AgentLoopGoal {
            desired_outcome: row.try_get("desired_outcome")?,
            completion_criteria: row.try_get("completion_criteria")?,
            current_state: row.try_get("current_state")?,
            next_step: row.try_get("next_step")?,
            goal_status: row.try_get("goal_status")?,
            blocker: row.try_get("blocker")?,
            checks_done: row.try_get("checks_done")?,
            max_checks: row.try_get("max_checks")?,
            expires_at: row.try_get("expires_at")?,
            completed_at: row.try_get("completed_at")?,
            updated_at: row.try_get("updated_at")?,
        },
    ))
}

const GOAL_COLUMNS: &str =
    "loop_id, desired_outcome, completion_criteria, current_state, next_step, \
     goal_status, blocker, checks_done, max_checks, expires_at, completed_at, updated_at";

pub(super) async fn load_goal(pool: &SqlitePool, loop_id: &str) -> Result<Option<AgentLoopGoal>> {
    let row = sqlx::query(&format!(
        "SELECT {GOAL_COLUMNS} FROM agent_loop_goals WHERE loop_id = ?1"
    ))
    .bind(loop_id)
    .fetch_optional(pool)
    .await?;
    row.as_ref()
        .map(map_goal_row)
        .transpose()
        .map(|opt| opt.map(|(_, g)| g))
}

pub(super) async fn load_goals_map(pool: &SqlitePool) -> Result<HashMap<String, AgentLoopGoal>> {
    let rows = sqlx::query(&format!("SELECT {GOAL_COLUMNS} FROM agent_loop_goals"))
        .fetch_all(pool)
        .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for row in &rows {
        let (loop_id, goal) = map_goal_row(row)?;
        map.insert(loop_id, goal);
    }
    Ok(map)
}

pub(super) async fn insert_goal_in(
    tx: &mut SqliteConnection,
    loop_id: &str,
    goal: &ValidatedGoal,
    now_str: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO agent_loop_goals \
         (loop_id, desired_outcome, completion_criteria, current_state, next_step, \
          goal_status, blocker, checks_done, max_checks, expires_at, completed_at, updated_at) \
         VALUES (?1, ?2, ?3, NULL, ?4, 'active', NULL, 0, ?5, ?6, NULL, ?7)",
    )
    .bind(loop_id)
    .bind(&goal.desired_outcome)
    .bind(&goal.completion_criteria)
    .bind(&goal.next_step)
    .bind(goal.max_checks)
    .bind(&goal.expires_at)
    .bind(now_str)
    .execute(tx)
    .await?;
    Ok(())
}

pub(super) enum GoalBudgetOutcome {
    /// Not a goal loop, or budget available and `checks_done` incremented atomically.
    Proceed,
    /// Goal is no longer active; loop should be disabled and skipped.
    Inactive,
    /// Goal exceeded `max_checks` or `expires_at`; already marked `expired` and loop disabled.
    Expired,
}

/// Checks and atomically consumes one check from `agent_loop_goals` inside the dispatch write lock.
/// There is no generation counter or progress path that can reset `checks_done`.
pub(super) async fn consume_goal_budget_in(
    tx: &mut SqliteConnection,
    loop_id: &str,
    now: DateTime<Utc>,
) -> Result<GoalBudgetOutcome> {
    let row = sqlx::query(
        "SELECT goal_status, checks_done, max_checks, expires_at \
         FROM agent_loop_goals WHERE loop_id = ?1",
    )
    .bind(loop_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(GoalBudgetOutcome::Proceed);
    };
    let status: String = row.try_get("goal_status")?;
    let checks_done: i64 = row.try_get("checks_done")?;
    let max_checks: i64 = row.try_get("max_checks")?;
    let expires_at: Option<String> = row.try_get("expires_at")?;
    let now_str = format_utc(now);

    if status != GOAL_STATUS_ACTIVE {
        sqlx::query(
            "UPDATE agent_loops SET enabled = 0, next_run_at = NULL, updated_at = ?2 WHERE id = ?1",
        )
        .bind(loop_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;
        return Ok(GoalBudgetOutcome::Inactive);
    }
    let expired_by_time = expires_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|dt| dt.with_timezone(&Utc) <= now);
    if expired_by_time || checks_done >= max_checks {
        sqlx::query(
            "UPDATE agent_loop_goals \
             SET goal_status = 'expired', blocker = 'goal_expired', updated_at = ?2 \
             WHERE loop_id = ?1",
        )
        .bind(loop_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE agent_loops \
             SET enabled = 0, next_run_at = NULL, last_status = 'expired', \
                 last_error = 'goal reached its check limit or expiry', updated_at = ?2 \
             WHERE id = ?1",
        )
        .bind(loop_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await?;
        return Ok(GoalBudgetOutcome::Expired);
    }

    let updated = sqlx::query(
        "UPDATE agent_loop_goals \
         SET checks_done = checks_done + 1, updated_at = ?2 \
         WHERE loop_id = ?1 AND goal_status = 'active' AND checks_done < max_checks",
    )
    .bind(loop_id)
    .bind(&now_str)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Ok(GoalBudgetOutcome::Expired);
    }
    Ok(GoalBudgetOutcome::Proceed)
}

pub(super) async fn update_goal_progress(
    pool: &SqlitePool,
    loop_id: &str,
    current_state: Option<&str>,
    next_step: Option<&str>,
    now: DateTime<Utc>,
) -> Result<AgentLoopGoal> {
    let now_str = format_utc(now);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let existing = sqlx::query(&format!(
        "SELECT {GOAL_COLUMNS} FROM agent_loop_goals WHERE loop_id = ?1"
    ))
    .bind(loop_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("routine {loop_id} is not a goal")))?;
    let (_, goal) = map_goal_row(&existing)?;
    if goal.goal_status != GOAL_STATUS_ACTIVE {
        return Err(AppError::Conflict(format!(
            "goal is already {}",
            goal.goal_status
        )));
    }
    let next_current = current_state
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(goal.current_state.as_deref());
    let next_step_val = next_step
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(goal.next_step.as_deref());
    sqlx::query(
        "UPDATE agent_loop_goals \
         SET current_state = ?2, next_step = ?3, updated_at = ?4 \
         WHERE loop_id = ?1",
    )
    .bind(loop_id)
    .bind(next_current)
    .bind(next_step_val)
    .bind(&now_str)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    load_goal(pool, loop_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("routine {loop_id} is not a goal")))
}

pub(super) async fn transition_goal_terminal(
    pool: &SqlitePool,
    loop_id: &str,
    target_status: &str,
    detail: Option<&str>,
    now: DateTime<Utc>,
) -> Result<AgentLoopGoal> {
    let now_str = format_utc(now);
    let detail = detail.map(str::trim).filter(|s| !s.is_empty());
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let status: Option<String> =
        sqlx::query_scalar("SELECT goal_status FROM agent_loop_goals WHERE loop_id = ?1")
            .bind(loop_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(current) = status else {
        return Err(AppError::NotFound(format!(
            "routine {loop_id} is not a goal"
        )));
    };
    if current != GOAL_STATUS_ACTIVE {
        return Err(AppError::Conflict(format!("goal is already {current}")));
    }
    let completed_at = (target_status == GOAL_STATUS_COMPLETED).then_some(now_str.as_str());
    let blocker = (matches!(target_status, GOAL_STATUS_BLOCKED | GOAL_STATUS_ABANDONED))
        .then_some(detail)
        .flatten();
    let current_state = (target_status == GOAL_STATUS_COMPLETED)
        .then_some(detail)
        .flatten();
    sqlx::query(
        "UPDATE agent_loop_goals \
         SET goal_status = ?2, \
             current_state = COALESCE(?3, current_state), \
             blocker = ?4, \
             completed_at = ?5, \
             updated_at = ?6 \
         WHERE loop_id = ?1",
    )
    .bind(loop_id)
    .bind(target_status)
    .bind(current_state)
    .bind(blocker)
    .bind(completed_at)
    .bind(&now_str)
    .execute(&mut *tx)
    .await?;
    // Only disable scheduling on `agent_loops`; leave `last_status`/`last_error` owned by
    // `finish_run_by_message_in` so end-of-turn completion never overwrites goal state.
    sqlx::query(
        "UPDATE agent_loops \
         SET enabled = 0, next_run_at = NULL, updated_at = ?2 \
         WHERE id = ?1",
    )
    .bind(loop_id)
    .bind(&now_str)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    load_goal(pool, loop_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("routine {loop_id} is not a goal")))
}
