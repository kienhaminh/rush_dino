//! SQLite persistence for scheduled routines and their run history.
use chrono::{DateTime, SecondsFormat, Utc};
use rushdino_common::{AppError, Result, db};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::types::{NewRoutine, Routine, RoutineRun, RoutineTimezone, RoutineUpdate};
use crate::constants::ROUTINE_RUNS_MAX_LIMIT;

/// SQLite-backed store sharing `sessions.db`'s [`SqlitePool`].
#[derive(Clone)]
pub struct RoutineStore {
    pool: SqlitePool,
}

impl RoutineStore {
    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    pub async fn create(&self, input: NewRoutine, now: DateTime<Utc>) -> Result<Routine> {
        let name = input.name.trim();
        let prompt = input.prompt.trim();
        if name.is_empty() {
            return Err(AppError::Validation("routine name is required".into()));
        }
        if prompt.is_empty() {
            return Err(AppError::Validation("routine prompt is required".into()));
        }
        input.schedule.validate(now)?;
        let (kind, value, tz) = input.schedule.to_columns();
        let next_run_at = if input.enabled {
            input
                .schedule
                .next_run_after(now)?
                .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
        } else {
            None
        };
        let id = Uuid::new_v4().to_string();
        let bot_id = normalize_bot_id(&input.bot_id);
        let ts = now.to_rfc3339_opts(SecondsFormat::Millis, true);

        sqlx::query(
            "INSERT INTO routines (
                id, bot_id, name, prompt, schedule_kind, schedule_value, timezone,
                quiet_if_empty, enabled, next_run_at, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&bot_id)
        .bind(name)
        .bind(prompt)
        .bind(kind)
        .bind(&value)
        .bind(tz.as_str())
        .bind(i64::from(input.quiet_if_empty))
        .bind(i64::from(input.enabled))
        .bind(&next_run_at)
        .bind(&ts)
        .bind(&ts)
        .execute(&self.pool)
        .await?;

        self.get(&id)
            .await?
            .ok_or_else(|| AppError::Agent("created routine missing from store".into()))
    }

    pub async fn get(&self, id: &str) -> Result<Option<Routine>> {
        let row = sqlx::query(
            "SELECT id, bot_id, name, prompt, schedule_kind, schedule_value, timezone,
                    quiet_if_empty, enabled, next_run_at, last_run_at, last_status, last_error,
                    created_at, updated_at
             FROM routines WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(row_to_routine))
    }

    pub async fn list(&self, bot_id: Option<&str>) -> Result<Vec<Routine>> {
        let rows = if let Some(bot) = bot_id.map(str::trim).filter(|s| !s.is_empty()) {
            sqlx::query(
                "SELECT id, bot_id, name, prompt, schedule_kind, schedule_value, timezone,
                        quiet_if_empty, enabled, next_run_at, last_run_at, last_status, last_error,
                        created_at, updated_at
                 FROM routines WHERE bot_id = ? ORDER BY updated_at DESC",
            )
            .bind(bot)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT id, bot_id, name, prompt, schedule_kind, schedule_value, timezone,
                        quiet_if_empty, enabled, next_run_at, last_run_at, last_status, last_error,
                        created_at, updated_at
                 FROM routines ORDER BY updated_at DESC",
            )
            .fetch_all(&self.pool)
            .await?
        };
        Ok(rows.into_iter().map(row_to_routine).collect())
    }

    pub async fn update(
        &self,
        id: &str,
        patch: RoutineUpdate,
        now: DateTime<Utc>,
    ) -> Result<Routine> {
        let existing = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("routine '{id}' not found")))?;

        let name = patch
            .name
            .as_deref()
            .map(str::trim)
            .unwrap_or(&existing.name);
        if name.is_empty() {
            return Err(AppError::Validation("routine name cannot be empty".into()));
        }
        let prompt = patch
            .prompt
            .as_deref()
            .map(str::trim)
            .unwrap_or(&existing.prompt);
        if prompt.is_empty() {
            return Err(AppError::Validation(
                "routine prompt cannot be empty".into(),
            ));
        }

        let schedule_changed = patch.schedule.is_some();
        let schedule = match patch.schedule {
            Some(s) => {
                s.validate(now)?;
                s
            }
            None => existing.schedule()?,
        };
        let enabled = patch.enabled.unwrap_or(existing.enabled);
        let quiet_if_empty = patch.quiet_if_empty.unwrap_or(existing.quiet_if_empty);
        let (kind, value, tz) = schedule.to_columns();
        let next_run_at = if !enabled {
            None
        } else if schedule_changed || !existing.enabled || existing.next_run_at.is_none() {
            schedule
                .next_run_after(now)?
                .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
        } else {
            existing.next_run_at.clone()
        };
        let ts = now.to_rfc3339_opts(SecondsFormat::Millis, true);

        sqlx::query(
            "UPDATE routines
             SET name = ?, prompt = ?, schedule_kind = ?, schedule_value = ?, timezone = ?,
                 quiet_if_empty = ?, enabled = ?, next_run_at = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(name)
        .bind(prompt)
        .bind(kind)
        .bind(&value)
        .bind(tz.as_str())
        .bind(i64::from(quiet_if_empty))
        .bind(i64::from(enabled))
        .bind(&next_run_at)
        .bind(&ts)
        .bind(id)
        .execute(&self.pool)
        .await?;

        self.get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("routine '{id}' not found")))
    }

    pub async fn delete(&self, id: &str) -> Result<bool> {
        let res = sqlx::query("DELETE FROM routines WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Returns all enabled routines whose `next_run_at <= now`.
    pub async fn due_routines(&self, now: DateTime<Utc>) -> Result<Vec<Routine>> {
        let cutoff = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let rows = sqlx::query(
            "SELECT id, bot_id, name, prompt, schedule_kind, schedule_value, timezone,
                    quiet_if_empty, enabled, next_run_at, last_run_at, last_status, last_error,
                    created_at, updated_at
             FROM routines
             WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?
             ORDER BY next_run_at ASC",
        )
        .bind(cutoff)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(row_to_routine).collect())
    }

    pub async fn start_run(
        &self,
        routine_id: &str,
        bot_id: &str,
        session_id: &str,
    ) -> Result<RoutineRun> {
        let id = Uuid::new_v4().to_string();
        let started_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        sqlx::query(
            "INSERT INTO routine_runs (id, routine_id, bot_id, session_id, status, started_at)
             VALUES (?, ?, ?, ?, 'running', ?)",
        )
        .bind(&id)
        .bind(routine_id)
        .bind(bot_id)
        .bind(session_id)
        .bind(&started_at)
        .execute(&self.pool)
        .await?;

        Ok(RoutineRun {
            id,
            routine_id: routine_id.to_owned(),
            bot_id: bot_id.to_owned(),
            session_id: session_id.to_owned(),
            trace_id: None,
            status: "running".to_owned(),
            summary: None,
            error: None,
            started_at,
            finished_at: None,
        })
    }

    /// Completes a run record and advances the routine's `next_run_at` (or disables `Once`).
    #[allow(clippy::too_many_arguments)]
    pub async fn finish_run(
        &self,
        run_id: &str,
        routine_id: &str,
        trace_id: Option<&str>,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<RoutineRun> {
        let finished_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        sqlx::query(
            "UPDATE routine_runs
             SET trace_id = ?, status = ?, summary = ?, error = ?, finished_at = ?
             WHERE id = ?",
        )
        .bind(trace_id)
        .bind(status)
        .bind(summary)
        .bind(error)
        .bind(&finished_at)
        .bind(run_id)
        .execute(&self.pool)
        .await?;

        if let Some(routine) = self.get(routine_id).await? {
            let schedule = routine.schedule()?;
            let (next_enabled, next_run_at) = if schedule.is_once() {
                (false, None)
            } else if routine.enabled {
                (
                    true,
                    schedule
                        .next_run_after(now)?
                        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true)),
                )
            } else {
                (false, None)
            };
            sqlx::query(
                "UPDATE routines
                 SET enabled = ?, next_run_at = ?, last_run_at = ?, last_status = ?,
                     last_error = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(i64::from(next_enabled))
            .bind(&next_run_at)
            .bind(&finished_at)
            .bind(status)
            .bind(error)
            .bind(&finished_at)
            .bind(routine_id)
            .execute(&self.pool)
            .await?;
        }

        let row = sqlx::query(
            "SELECT id, routine_id, bot_id, session_id, trace_id, status, summary, error,
                    started_at, finished_at
             FROM routine_runs WHERE id = ?",
        )
        .bind(run_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row_to_run(row))
    }

    pub async fn list_runs(&self, routine_id: &str, limit: usize) -> Result<Vec<RoutineRun>> {
        let cap = limit.clamp(1, ROUTINE_RUNS_MAX_LIMIT) as i64;
        let rows = sqlx::query(
            "SELECT id, routine_id, bot_id, session_id, trace_id, status, summary, error,
                    started_at, finished_at
             FROM routine_runs
             WHERE routine_id = ?
             ORDER BY started_at DESC
             LIMIT ?",
        )
        .bind(routine_id)
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(row_to_run).collect())
    }

    /// Returns the most recent non-empty summary reported to the user for `routine_id`.
    pub async fn latest_summary(&self, routine_id: &str) -> Result<Option<String>> {
        let row = sqlx::query(
            "SELECT summary FROM routine_runs
             WHERE routine_id = ? AND status = 'ok' AND summary IS NOT NULL AND TRIM(summary) != ''
             ORDER BY started_at DESC
             LIMIT 1",
        )
        .bind(routine_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.and_then(|r| r.get::<Option<String>, _>("summary")))
    }
}

fn normalize_bot_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "main".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn row_to_routine(r: sqlx::sqlite::SqliteRow) -> Routine {
    let tz: String = r.get("timezone");
    Routine {
        id: r.get("id"),
        bot_id: r.get("bot_id"),
        name: r.get("name"),
        prompt: r.get("prompt"),
        schedule_kind: r.get("schedule_kind"),
        schedule_value: r.get("schedule_value"),
        timezone: RoutineTimezone::parse(&tz),
        quiet_if_empty: r.get::<i64, _>("quiet_if_empty") != 0,
        enabled: r.get::<i64, _>("enabled") != 0,
        next_run_at: r.get("next_run_at"),
        last_run_at: r.get("last_run_at"),
        last_status: r.get("last_status"),
        last_error: r.get("last_error"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

fn row_to_run(r: sqlx::sqlite::SqliteRow) -> RoutineRun {
    RoutineRun {
        id: r.get("id"),
        routine_id: r.get("routine_id"),
        bot_id: r.get("bot_id"),
        session_id: r.get("session_id"),
        trace_id: r.get("trace_id"),
        status: r.get("status"),
        summary: r.get("summary"),
        error: r.get("error"),
        started_at: r.get("started_at"),
        finished_at: r.get("finished_at"),
    }
}
