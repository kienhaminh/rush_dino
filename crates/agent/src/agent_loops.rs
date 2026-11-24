//! Recurring agent loops: schedule definitions, due dispatch into `AgentMessageStore`,
//! and `auto_pause`-aware execution.

use std::sync::Arc;

use chrono::{DateTime, Datelike, Duration, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    background_model::BackgroundModels,
    safety::{AutoPause, ItemKind},
    team_ops::{normalize_agent_name, validate_model_tier},
};

const MIN_INTERVAL_SECS: i64 = 1;
const MAX_INTERVAL_SECS: i64 = 365 * 24 * 3600;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentLoop {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_secs: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron_expr: Option<String>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct CreateAgentLoopInput {
    pub agent_id: String,
    pub name: String,
    pub prompt: String,
    pub interval_secs: Option<i64>,
    pub cron_expr: Option<String>,
    pub enabled: Option<bool>,
    pub model_tier: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateAgentLoopInput {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub interval_secs: Option<Option<i64>>,
    pub cron_expr: Option<Option<String>>,
    pub enabled: Option<bool>,
    pub model_tier: Option<Option<String>>,
}

pub struct AgentLoopStore {
    pool: Arc<SqlitePool>,
}

impl AgentLoopStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    fn map_row(row: sqlx::sqlite::SqliteRow) -> Result<AgentLoop> {
        Ok(AgentLoop {
            id: row.try_get("id")?,
            agent_id: row.try_get("agent_id")?,
            name: row.try_get("name")?,
            prompt: row.try_get("prompt")?,
            interval_secs: row.try_get("interval_secs")?,
            cron_expr: row.try_get("cron_expr")?,
            enabled: row.try_get::<i64, _>("enabled")? != 0,
            model_tier: row.try_get("model_tier")?,
            next_run_at: row.try_get("next_run_at")?,
            last_run_at: row.try_get("last_run_at")?,
            last_message_id: row.try_get("last_message_id")?,
            last_status: row.try_get("last_status")?,
            last_error: row.try_get("last_error")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    }

    pub async fn list(&self, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
        let rows = match agent_id.map(normalize_agent_name).filter(|s| !s.is_empty()) {
            Some(agent_id) => {
                sqlx::query(
                    "SELECT id, agent_id, name, prompt, interval_secs, cron_expr, enabled, \
                     model_tier, next_run_at, last_run_at, last_message_id, last_status, \
                     last_error, created_at, updated_at \
                     FROM agent_loops WHERE agent_id = ?1 ORDER BY created_at DESC, name ASC",
                )
                .bind(agent_id)
                .fetch_all(self.pool.as_ref())
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT id, agent_id, name, prompt, interval_secs, cron_expr, enabled, \
                     model_tier, next_run_at, last_run_at, last_message_id, last_status, \
                     last_error, created_at, updated_at \
                     FROM agent_loops ORDER BY created_at DESC, name ASC",
                )
                .fetch_all(self.pool.as_ref())
                .await?
            }
        };
        rows.into_iter().map(Self::map_row).collect()
    }

    pub async fn get(&self, id: &str) -> Result<Option<AgentLoop>> {
        let row = sqlx::query(
            "SELECT id, agent_id, name, prompt, interval_secs, cron_expr, enabled, \
             model_tier, next_run_at, last_run_at, last_message_id, last_status, \
             last_error, created_at, updated_at \
             FROM agent_loops WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(Self::map_row).transpose()
    }

    pub async fn create(
        &self,
        agent_manager: &AgentManager,
        input: CreateAgentLoopInput,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        let agent_id = normalize_agent_name(&input.agent_id);
        if agent_id.is_empty() {
            return Err(AppError::Validation("agentId is required".to_owned()));
        }
        if agent_manager.get(&agent_id).is_none() {
            return Err(AppError::Validation(format!("unknown agent: {agent_id}")));
        }

        let name = input.name.trim().to_owned();
        if name.is_empty() {
            return Err(AppError::Validation("loop name is required".to_owned()));
        }
        let prompt = input.prompt.trim().to_owned();
        if prompt.is_empty() {
            return Err(AppError::Validation("loop prompt is required".to_owned()));
        }

        let cron_expr = input
            .cron_expr
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let schedule = validate_schedule(input.interval_secs, cron_expr.as_deref())?;
        let model_tier = input
            .model_tier
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(validate_model_tier)
            .transpose()?;

        let enabled = input.enabled.unwrap_or(true);
        let next_run_at = enabled.then(|| format_utc(schedule.next_after(now)));
        let now_str = format_utc(now);
        let id = Uuid::new_v4().to_string();

        sqlx::query(
            "INSERT INTO agent_loops \
             (id, agent_id, name, prompt, interval_secs, cron_expr, enabled, model_tier, \
              next_run_at, last_run_at, last_message_id, last_status, last_error, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, NULL, NULL, NULL, ?10, ?10)",
        )
        .bind(&id)
        .bind(&agent_id)
        .bind(&name)
        .bind(&prompt)
        .bind(input.interval_secs)
        .bind(&cron_expr)
        .bind(i64::from(enabled))
        .bind(&model_tier)
        .bind(&next_run_at)
        .bind(&now_str)
        .execute(self.pool.as_ref())
        .await?;

        self.get(&id)
            .await?
            .ok_or_else(|| AppError::Agent("failed to reload created agent loop".to_owned()))
    }

    pub async fn update(
        &self,
        id: &str,
        input: UpdateAgentLoopInput,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        let current = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))?;

        let name = match input.name {
            Some(raw) => {
                let trimmed = raw.trim().to_owned();
                if trimmed.is_empty() {
                    return Err(AppError::Validation("loop name is required".to_owned()));
                }
                trimmed
            }
            None => current.name,
        };
        let prompt = match input.prompt {
            Some(raw) => {
                let trimmed = raw.trim().to_owned();
                if trimmed.is_empty() {
                    return Err(AppError::Validation("loop prompt is required".to_owned()));
                }
                trimmed
            }
            None => current.prompt,
        };
        let interval_secs = match input.interval_secs {
            Some(val) => val,
            None => current.interval_secs,
        };
        let previous_cron_expr = current.cron_expr.clone();
        let cron_expr = match input.cron_expr {
            Some(val) => val
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            None => current.cron_expr,
        };
        let schedule = validate_schedule(interval_secs, cron_expr.as_deref())?;
        let model_tier = match input.model_tier {
            Some(val) => val
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(validate_model_tier)
                .transpose()?,
            None => current.model_tier,
        };
        let enabled = input.enabled.unwrap_or(current.enabled);
        let schedule_changed = interval_secs != current.interval_secs
            || cron_expr != previous_cron_expr
            || (enabled && !current.enabled);
        let next_run_at = if !enabled {
            None
        } else if schedule_changed || current.next_run_at.is_none() {
            Some(format_utc(schedule.next_after(now)))
        } else {
            current.next_run_at
        };
        let now_str = format_utc(now);

        sqlx::query(
            "UPDATE agent_loops \
             SET name = ?2, prompt = ?3, interval_secs = ?4, cron_expr = ?5, enabled = ?6, \
                 model_tier = ?7, next_run_at = ?8, updated_at = ?9 \
             WHERE id = ?1",
        )
        .bind(id)
        .bind(&name)
        .bind(&prompt)
        .bind(interval_secs)
        .bind(&cron_expr)
        .bind(i64::from(enabled))
        .bind(&model_tier)
        .bind(&next_run_at)
        .bind(&now_str)
        .execute(self.pool.as_ref())
        .await?;

        self.get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        let result = sqlx::query("DELETE FROM agent_loops WHERE id = ?1")
            .bind(id)
            .execute(self.pool.as_ref())
            .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("unknown agent loop: {id}")));
        }
        Ok(())
    }

    /// Dispatches all due enabled loops into `AgentMessageStore`, respecting `auto_pause`.
    pub async fn dispatch_due(
        &self,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        auto_pause: &AutoPause,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        let now_str = format_utc(now);
        let rows = sqlx::query(
            "SELECT id, agent_id, name, prompt, interval_secs, cron_expr, enabled, \
             model_tier, next_run_at, last_run_at, last_message_id, last_status, \
             last_error, created_at, updated_at \
             FROM agent_loops \
             WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1 \
             ORDER BY next_run_at ASC",
        )
        .bind(&now_str)
        .fetch_all(self.pool.as_ref())
        .await?;

        let mut dispatched = 0usize;
        for row in rows {
            let loop_item = Self::map_row(row)?;
            match self
                .execute_dispatch(
                    &loop_item,
                    agent_manager,
                    message_store,
                    auto_pause,
                    background,
                    now,
                )
                .await
            {
                Ok(Some(_)) => dispatched += 1,
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(loop_id = %loop_item.id, agent_id = %loop_item.agent_id, error = %err, "agent loop dispatch failed");
                }
            }
        }
        Ok(dispatched)
    }

    /// Manually triggers one loop immediately, respecting `auto_pause`.
    pub async fn run_now(
        &self,
        id: &str,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        auto_pause: &AutoPause,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<(AgentLoop, AgentMessage)> {
        let loop_item = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))?;
        if auto_pause
            .is_paused(ItemKind::Agent, &loop_item.agent_id)
            .await?
        {
            self.record_outcome(
                &loop_item,
                None,
                None,
                "skipped_paused",
                Some("agent is auto-paused"),
                now,
            )
            .await?;
            return Err(crate::safety::agent_paused(&loop_item.agent_id));
        }

        let Some(template) = agent_manager.get(&loop_item.agent_id) else {
            return Err(AppError::Validation(format!(
                "unknown agent: {}",
                loop_item.agent_id
            )));
        };
        if !template.inbox_enabled {
            return Err(AppError::Validation(format!(
                "agent {} has inbox disabled",
                loop_item.agent_id
            )));
        }

        let msg = self
            .send_loop_message(&loop_item, message_store, background)
            .await?;
        let updated = self
            .record_outcome(
                &loop_item,
                Some(&msg.id),
                Some(now),
                "dispatched",
                None,
                now,
            )
            .await?;
        Ok((updated, msg))
    }

    async fn execute_dispatch(
        &self,
        loop_item: &AgentLoop,
        agent_manager: &AgentManager,
        message_store: &AgentMessageStore,
        auto_pause: &AutoPause,
        background: Option<&BackgroundModels>,
        now: DateTime<Utc>,
    ) -> Result<Option<AgentMessage>> {
        if auto_pause
            .is_paused(ItemKind::Agent, &loop_item.agent_id)
            .await?
        {
            self.record_outcome(
                loop_item,
                None,
                None,
                "skipped_paused",
                Some("agent is auto-paused"),
                now,
            )
            .await?;
            return Ok(None);
        }

        let Some(template) = agent_manager.get(&loop_item.agent_id) else {
            self.record_outcome(
                loop_item,
                None,
                None,
                "failed",
                Some(&format!("unknown agent: {}", loop_item.agent_id)),
                now,
            )
            .await?;
            return Ok(None);
        };
        if !template.inbox_enabled {
            self.record_outcome(
                loop_item,
                None,
                None,
                "skipped_disabled",
                Some("agent inbox is disabled"),
                now,
            )
            .await?;
            return Ok(None);
        }

        match self
            .send_loop_message(loop_item, message_store, background)
            .await
        {
            Ok(msg) => {
                self.record_outcome(loop_item, Some(&msg.id), Some(now), "dispatched", None, now)
                    .await?;
                Ok(Some(msg))
            }
            Err(err) => {
                let err_str = err.to_string();
                let _ = self
                    .record_outcome(loop_item, None, None, "failed", Some(&err_str), now)
                    .await;
                Err(err)
            }
        }
    }

    async fn send_loop_message(
        &self,
        loop_item: &AgentLoop,
        message_store: &AgentMessageStore,
        background: Option<&BackgroundModels>,
    ) -> Result<AgentMessage> {
        let (assignment_tier, assignment_profile_id, assignment_model) =
            match (loop_item.model_tier.as_deref(), background) {
                (Some(tier), Some(bg)) => match bg.selected_profile().await {
                    Ok(selected) => (
                        Some(tier.to_owned()),
                        Some(selected.profile_id),
                        Some(selected.provider.model().to_owned()),
                    ),
                    Err(_) => (None, None, None),
                },
                _ => (None, None, None),
            };
        let content = format!(
            "[Recurring loop: {}]\n\n{}",
            loop_item.name, loop_item.prompt
        );
        message_store
            .send_structured(SendMessageOptions {
                from: "loop".to_owned(),
                to: loop_item.agent_id.clone(),
                content,
                state: AgentMessageState::Pending,
                kind: Some("request".to_owned()),
                assignment_tier,
                assignment_profile_id,
                assignment_model,
                ..Default::default()
            })
            .await
    }

    async fn record_outcome(
        &self,
        loop_item: &AgentLoop,
        message_id: Option<&str>,
        ran_at: Option<DateTime<Utc>>,
        status: &str,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        let next_run_at = if loop_item.enabled {
            validate_schedule(loop_item.interval_secs, loop_item.cron_expr.as_deref())
                .ok()
                .map(|schedule| format_utc(schedule.next_after(now)))
        } else {
            None
        };
        let last_run_at = ran_at
            .map(format_utc)
            .or_else(|| loop_item.last_run_at.clone());
        let last_message_id = message_id
            .map(str::to_owned)
            .or_else(|| loop_item.last_message_id.clone());
        let now_str = format_utc(now);

        sqlx::query(
            "UPDATE agent_loops \
             SET next_run_at = ?2, last_run_at = ?3, last_message_id = ?4, \
                 last_status = ?5, last_error = ?6, updated_at = ?7 \
             WHERE id = ?1",
        )
        .bind(&loop_item.id)
        .bind(&next_run_at)
        .bind(&last_run_at)
        .bind(&last_message_id)
        .bind(status)
        .bind(error)
        .bind(&now_str)
        .execute(self.pool.as_ref())
        .await?;

        self.get(&loop_item.id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {}", loop_item.id)))
    }
}

fn format_utc(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[derive(Debug, Clone)]
enum LoopSchedule {
    Interval(i64),
    Cron(CronSchedule),
}

impl LoopSchedule {
    fn next_after(&self, after: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Self::Interval(secs) => after + Duration::seconds(*secs),
            Self::Cron(cron) => cron.next_after(after),
        }
    }
}

fn validate_schedule(interval_secs: Option<i64>, cron_expr: Option<&str>) -> Result<LoopSchedule> {
    let cron_trimmed = cron_expr.map(str::trim).filter(|s| !s.is_empty());
    match (interval_secs, cron_trimmed) {
        (Some(_), Some(_)) => Err(AppError::Validation(
            "specify either intervalSecs or cronExpr, not both".to_owned(),
        )),
        (None, None) => Err(AppError::Validation(
            "either intervalSecs or cronExpr is required".to_owned(),
        )),
        (Some(secs), None) => {
            if !(MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&secs) {
                return Err(AppError::Validation(format!(
                    "intervalSecs must be between {MIN_INTERVAL_SECS} and {MAX_INTERVAL_SECS}"
                )));
            }
            Ok(LoopSchedule::Interval(secs))
        }
        (None, Some(expr)) => Ok(LoopSchedule::Cron(CronSchedule::parse(expr)?)),
    }
}

#[derive(Debug, Clone)]
struct CronField {
    wildcard: bool,
    allowed: Vec<bool>,
}

impl CronField {
    fn parse(raw: &str, min: u32, max: u32, map_seven_to_zero: bool) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation("empty cron field".to_owned()));
        }
        let wildcard = trimmed == "*";
        let mut allowed = vec![false; (max + 1) as usize];

        for part in trimmed.split(',') {
            let part = part.trim();
            if part.is_empty() {
                return Err(AppError::Validation(format!(
                    "invalid cron part in {raw:?}"
                )));
            }
            let (range_part, step) = match part.split_once('/') {
                Some((left, step_raw)) => {
                    let step: u32 = step_raw.parse().map_err(|_| {
                        AppError::Validation(format!("invalid cron step {step_raw:?}"))
                    })?;
                    if step == 0 {
                        return Err(AppError::Validation(
                            "cron step must be positive".to_owned(),
                        ));
                    }
                    (left, step)
                }
                None => (part, 1),
            };

            let (start, end) = if range_part == "*" {
                (min, max)
            } else if let Some((a, b)) = range_part.split_once('-') {
                let start: u32 = a
                    .parse()
                    .map_err(|_| AppError::Validation(format!("invalid cron value {a:?}")))?;
                let end: u32 = b
                    .parse()
                    .map_err(|_| AppError::Validation(format!("invalid cron value {b:?}")))?;
                if start < min || end > max || start > end {
                    return Err(AppError::Validation(format!(
                        "cron range {start}-{end} out of bounds {min}..={max}"
                    )));
                }
                (start, end)
            } else {
                let single: u32 = range_part.parse().map_err(|_| {
                    AppError::Validation(format!("invalid cron value {range_part:?}"))
                })?;
                if single < min || single > max {
                    return Err(AppError::Validation(format!(
                        "cron value {single} out of bounds {min}..={max}"
                    )));
                }
                (single, if step > 1 { max } else { single })
            };

            let mut v = start;
            while v <= end {
                let normalized = if map_seven_to_zero && v == 7 { 0 } else { v };
                allowed[normalized as usize] = true;
                v = v.saturating_add(step);
            }
        }

        Ok(Self { wildcard, allowed })
    }

    fn matches(&self, value: u32) -> bool {
        self.allowed.get(value as usize).copied().unwrap_or(false)
    }
}

#[derive(Debug, Clone)]
pub struct CronSchedule {
    minute: CronField,
    hour: CronField,
    dom: CronField,
    month: CronField,
    dow: CronField,
}

impl CronSchedule {
    pub fn parse(expr: &str) -> Result<Self> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(AppError::Validation(
                "cronExpr must be a 5-field UTC expression (minute hour day-of-month month day-of-week)"
                    .to_owned(),
            ));
        }
        Ok(Self {
            minute: CronField::parse(fields[0], 0, 59, false)?,
            hour: CronField::parse(fields[1], 0, 23, false)?,
            dom: CronField::parse(fields[2], 1, 31, false)?,
            month: CronField::parse(fields[3], 1, 12, false)?,
            dow: CronField::parse(fields[4], 0, 7, true)?,
        })
    }

    pub fn next_after(&self, after: DateTime<Utc>) -> DateTime<Utc> {
        let truncated = after
            .with_second(0)
            .and_then(|dt| dt.with_nanosecond(0))
            .unwrap_or(after);
        let mut candidate = truncated + Duration::minutes(1);
        // Bound search to 4 years (~2.1M minutes; fast day/hour skipping keeps this < 2k iterations).
        let limit = truncated + Duration::days(366 * 4);
        while candidate <= limit {
            if !self.month.matches(candidate.month()) {
                candidate = (candidate + Duration::days(1))
                    .date_naive()
                    .and_hms_opt(0, 0, 0)
                    .map(|naive| naive.and_utc())
                    .unwrap_or(candidate + Duration::days(1));
                continue;
            }
            let dom_ok = self.dom.matches(candidate.day());
            let dow_ok = self.dow.matches(candidate.weekday().num_days_from_sunday());
            let day_matches = if !self.dom.wildcard && !self.dow.wildcard {
                dom_ok || dow_ok
            } else {
                dom_ok && dow_ok
            };
            if !day_matches {
                candidate = (candidate + Duration::days(1))
                    .date_naive()
                    .and_hms_opt(0, 0, 0)
                    .map(|naive| naive.and_utc())
                    .unwrap_or(candidate + Duration::days(1));
                continue;
            }
            if !self.hour.matches(candidate.hour()) {
                candidate = (candidate + Duration::hours(1))
                    .with_minute(0)
                    .unwrap_or(candidate + Duration::hours(1));
                continue;
            }
            if !self.minute.matches(candidate.minute()) {
                candidate += Duration::minutes(1);
                continue;
            }
            return candidate;
        }
        after + Duration::minutes(1)
    }
}

#[cfg(test)]
#[path = "agent_loops_tests.rs"]
mod tests;
