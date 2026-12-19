use chrono::{DateTime, Utc};
use sqlx::Row;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    team_ops::{normalize_agent_name, validate_model_tier},
};

use super::{
    schedule::{
        format_utc, normalize_timezone, stored_schedule, validate_schedule, MAX_ENABLED_ROUTINES,
    },
    AgentLoop, AgentLoopRun, AgentLoopStore, AgentLoopUsage, CreateAgentLoopInput,
    UpdateAgentLoopInput,
};

impl AgentLoopStore {
    pub async fn list(&self, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
        let rows = match agent_id.map(normalize_agent_name).filter(|s| !s.is_empty()) {
            Some(agent_id) => {
                sqlx::query(
                    "SELECT id, agent_id, name, prompt, interval_secs, cron_expr, enabled, \
                     model_tier, timezone, quiet_if_empty, origin_chat_id, next_run_at, last_run_at, last_message_id, last_status, \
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
                     model_tier, timezone, quiet_if_empty, origin_chat_id, next_run_at, last_run_at, last_message_id, last_status, \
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
             model_tier, timezone, quiet_if_empty, origin_chat_id, next_run_at, last_run_at, last_message_id, last_status, \
             last_error, created_at, updated_at \
             FROM agent_loops WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(Self::map_row).transpose()
    }

    /// Whether `chat_id` is a live desktop chat a routine may report to.
    pub(crate) async fn origin_chat_available(&self, chat_id: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' \
             AND source IN ('desktop','session','desktop_peer') AND archived_at IS NULL)",
        )
        .bind(chat_id)
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    pub async fn create(
        &self,
        agent_manager: &AgentManager,
        input: CreateAgentLoopInput,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        self.create_with_origin(agent_manager, input, now, None)
            .await
    }

    pub async fn create_with_origin(
        &self,
        agent_manager: &AgentManager,
        input: CreateAgentLoopInput,
        now: DateTime<Utc>,
        origin_chat_id: Option<&str>,
    ) -> Result<AgentLoop> {
        let agent_id = normalize_agent_name(&input.agent_id);
        if agent_id.is_empty() {
            return Err(AppError::Validation("agentId is required".to_owned()));
        }
        let agent_id = agent_manager
            .resolve(&agent_id)
            .map_err(|_| AppError::Validation(format!("unknown agent: {agent_id}")))?;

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
        let timezone = normalize_timezone(input.timezone.as_deref())?;
        let quiet_if_empty = input.quiet_if_empty.unwrap_or(false);

        let enabled = input.enabled.unwrap_or(true);
        if enabled {
            self.ensure_room_for_enabled().await?;
        }
        let next_run_at =
            enabled.then(|| format_utc(schedule.next_after_in_tz(now, timezone.as_deref())));
        let now_str = format_utc(now);
        let id = Uuid::new_v4().to_string();

        sqlx::query(
            "INSERT INTO agent_loops \
             (id, agent_id, name, prompt, interval_secs, cron_expr, enabled, model_tier, \
              timezone, quiet_if_empty, next_run_at, last_run_at, last_message_id, last_status, last_error, created_at, updated_at, origin_chat_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, NULL, NULL, NULL, ?12, ?12, ?13)",
        )
        .bind(&id)
        .bind(&agent_id)
        .bind(&name)
        .bind(&prompt)
        .bind(input.interval_secs)
        .bind(&cron_expr)
        .bind(i64::from(enabled))
        .bind(&model_tier)
        .bind(&timezone)
        .bind(i64::from(quiet_if_empty))
        .bind(&next_run_at)
        .bind(&now_str)
        .bind(origin_chat_id)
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
        // A schedule saved before the 15-minute floor may stay as it is (it runs at the floor);
        // a changed one must meet it.
        let schedule = if interval_secs == current.interval_secs && cron_expr == previous_cron_expr
        {
            stored_schedule(interval_secs, cron_expr.as_deref())?
        } else {
            validate_schedule(interval_secs, cron_expr.as_deref())?
        };
        let model_tier = match input.model_tier {
            Some(val) => val
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(validate_model_tier)
                .transpose()?,
            None => current.model_tier,
        };
        let previous_timezone = current.timezone.clone();
        let timezone = match input.timezone {
            Some(val) => normalize_timezone(val.as_deref())?,
            None => current.timezone,
        };
        let quiet_if_empty = input.quiet_if_empty.unwrap_or(current.quiet_if_empty);
        let enabled = input.enabled.unwrap_or(current.enabled);
        if enabled && !current.enabled {
            self.ensure_room_for_enabled().await?;
        }
        let schedule_changed = interval_secs != current.interval_secs
            || cron_expr != previous_cron_expr
            || timezone != previous_timezone
            || (enabled && !current.enabled);
        let next_run_at = if !enabled {
            None
        } else if schedule_changed || current.next_run_at.is_none() {
            Some(format_utc(
                schedule.next_after_in_tz(now, timezone.as_deref()),
            ))
        } else {
            current.next_run_at
        };
        let now_str = format_utc(now);

        sqlx::query(
            "UPDATE agent_loops \
             SET name = ?2, prompt = ?3, interval_secs = ?4, cron_expr = ?5, enabled = ?6, \
                 model_tier = ?7, timezone = ?8, quiet_if_empty = ?9, next_run_at = ?10, updated_at = ?11 \
             WHERE id = ?1",
        )
        .bind(id)
        .bind(&name)
        .bind(&prompt)
        .bind(interval_secs)
        .bind(&cron_expr)
        .bind(i64::from(enabled))
        .bind(&model_tier)
        .bind(&timezone)
        .bind(i64::from(quiet_if_empty))
        .bind(&next_run_at)
        .bind(&now_str)
        .execute(self.pool.as_ref())
        .await?;

        self.get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))
    }

    /// Refuses to turn on one more routine once [`MAX_ENABLED_ROUTINES`] are on.
    async fn ensure_room_for_enabled(&self) -> Result<()> {
        let enabled: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_loops WHERE enabled = 1")
            .fetch_one(self.pool.as_ref())
            .await?;
        if enabled >= MAX_ENABLED_ROUTINES {
            return Err(AppError::Validation(format!(
                "{enabled} routines are already on, and at most {MAX_ENABLED_ROUTINES} can be; \
                 turn one off or delete one first"
            )));
        }
        Ok(())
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

    pub async fn finish_run_by_message(
        &self,
        loop_id: &str,
        message_id: &str,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        Self::finish_run_by_message_in(&mut conn, loop_id, message_id, status, summary, error, now)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn finish_run_by_message_in(
        conn: &mut sqlx::SqliteConnection,
        loop_id: &str,
        message_id: &str,
        status: &str,
        summary: Option<&str>,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let now_str = format_utc(now);
        sqlx::query(
            "UPDATE agent_loop_runs \
             SET status = ?2, summary = ?3, error = ?4, finished_at = ?5 \
             WHERE message_id = ?1",
        )
        .bind(message_id)
        .bind(status)
        .bind(summary)
        .bind(error)
        .bind(&now_str)
        .execute(&mut *conn)
        .await?;

        sqlx::query(
            "UPDATE agent_loops \
             SET last_status = ?2, last_error = ?3, updated_at = ?4 \
             WHERE id = ?1",
        )
        .bind(loop_id)
        .bind(status)
        .bind(error)
        .bind(&now_str)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    pub async fn list_runs(&self, loop_id: &str, limit: i64) -> Result<Vec<AgentLoopRun>> {
        let clamped = limit.clamp(1, 100);
        // usage_metrics also contains fallback estimates. The trace's breakdownScaled flag is
        // set only for provider-reported usage; require every successful call to have that
        // provenance and reconcile its counts before presenting the aggregate as reported.
        let rows = sqlx::query(
            "WITH history AS ( \
                 SELECT id, loop_id, agent_id, message_id, status, summary, error, started_at, finished_at \
                 FROM agent_loop_runs WHERE loop_id = ?1 ORDER BY started_at DESC LIMIT ?2 \
             ) \
             SELECT h.*, r.id AS run_id, t.trace_id AS trace_id, \
                 u.prompt_tokens, u.completion_tokens, u.total_tokens \
             FROM history h \
             LEFT JOIN runtime_runs r ON r.id = ( \
                 SELECT rr.id FROM runtime_runs rr \
                 WHERE rr.conversation_id = 'routine:' || h.message_id AND rr.source = 'routine' \
                 ORDER BY rr.created_at DESC, rr.id DESC LIMIT 1 \
             ) \
             LEFT JOIN trace_spans t ON t.span_id = ( \
                 SELECT s.span_id FROM trace_spans s \
                 WHERE s.conversation_id = 'routine:' || h.message_id \
                   AND s.parent_span_id IS NULL AND s.kind = 'request' \
                 ORDER BY s.created_at DESC, s.span_id DESC LIMIT 1 \
             ) \
             LEFT JOIN usage_metrics u ON u.id = ( \
                 SELECT um.id FROM usage_metrics um \
                 WHERE um.conversation_id = 'routine:' || h.message_id \
                   AND (r.id IS NULL OR um.created_at >= r.created_at) \
                   AND EXISTS ( \
                       SELECT 1 FROM trace_spans calls \
                       WHERE calls.trace_id = t.trace_id AND calls.kind = 'llm_call' AND calls.status = 'ok' \
                       GROUP BY calls.trace_id \
                       HAVING COUNT(*) = SUM(CASE WHEN json_valid(calls.attributes_json) THEN \
                           CASE WHEN json_extract(calls.attributes_json, '$.breakdownScaled') = 1 \
                             AND calls.prompt_tokens IS NOT NULL AND calls.completion_tokens IS NOT NULL \
                             THEN 1 ELSE 0 END ELSE 0 END) \
                         AND SUM(calls.prompt_tokens) = um.prompt_tokens \
                         AND SUM(calls.completion_tokens) = um.completion_tokens \
                   ) \
                 ORDER BY um.created_at DESC, um.id DESC LIMIT 1 \
             ) \
             ORDER BY h.started_at DESC",
        )
        .bind(loop_id)
        .bind(clamped)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.into_iter()
            .map(|row| {
                Ok(AgentLoopRun {
                    id: row.try_get("id")?,
                    loop_id: row.try_get("loop_id")?,
                    agent_id: row.try_get("agent_id")?,
                    message_id: row.try_get("message_id")?,
                    run_id: row.try_get("run_id")?,
                    trace_id: row.try_get("trace_id")?,
                    usage: match row.try_get::<Option<i64>, _>("total_tokens")? {
                        Some(total_tokens) => Some(AgentLoopUsage {
                            prompt_tokens: row.try_get("prompt_tokens")?,
                            completion_tokens: row.try_get("completion_tokens")?,
                            total_tokens,
                        }),
                        None => None,
                    },
                    status: row.try_get("status")?,
                    summary: row.try_get("summary")?,
                    error: row.try_get("error")?,
                    started_at: row.try_get("started_at")?,
                    finished_at: row.try_get("finished_at")?,
                })
            })
            .collect()
    }

    pub(super) async fn record_outcome(
        &self,
        loop_item: &AgentLoop,
        message_id: Option<&str>,
        ran_at: Option<DateTime<Utc>>,
        status: &str,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<AgentLoop> {
        let next_run_at = if loop_item.enabled {
            stored_schedule(loop_item.interval_secs, loop_item.cron_expr.as_deref())
                .ok()
                .map(|schedule| {
                    format_utc(schedule.next_after_in_tz(now, loop_item.timezone.as_deref()))
                })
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
             WHERE id = ?1 AND next_run_at IS ?8 AND enabled = ?9 AND updated_at = ?10 \
               AND agent_id = ?11 AND name = ?12 AND prompt = ?13 AND interval_secs IS ?14 \
               AND cron_expr IS ?15 AND model_tier IS ?16 AND timezone IS ?17 AND quiet_if_empty = ?18 \
               AND origin_chat_id IS ?19",
        )
        .bind(&loop_item.id)
        .bind(&next_run_at)
        .bind(&last_run_at)
        .bind(&last_message_id)
        .bind(status)
        .bind(error)
        .bind(&now_str)
        .bind(&loop_item.next_run_at)
        .bind(loop_item.enabled)
        .bind(&loop_item.updated_at)
        .bind(&loop_item.agent_id)
        .bind(&loop_item.name)
        .bind(&loop_item.prompt)
        .bind(loop_item.interval_secs)
        .bind(&loop_item.cron_expr)
        .bind(&loop_item.model_tier)
        .bind(&loop_item.timezone)
        .bind(loop_item.quiet_if_empty)
        .bind(&loop_item.origin_chat_id)
        .execute(self.pool.as_ref())
        .await?;

        self.get(&loop_item.id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {}", loop_item.id)))
    }
}
