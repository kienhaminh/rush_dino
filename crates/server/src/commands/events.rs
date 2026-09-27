//! Operator inspection of a task's executions: the persisted event feed a
//! reconnecting desktop resumes from, execution detail and artifact bytes.
use std::{sync::Arc, time::Duration};

use rushdino_common::commands::{CommandError, ErrorCode};
use serde_json::{json, Value};
use sqlx::Row;
use tokio::sync::broadcast;

use super::{artifact_commands::content_page, tasks::task_not_found, CommandService};

const PAGE_DEFAULT: i64 = 50;
const PAGE_MAX: i64 = 100;
const DETAIL_OUTPUT_MAX: u64 = 16 * 1024;
const FEED_POLL: Duration = Duration::from_millis(250);

/// A metadata-only notice that a task has events after `cursor`.
#[derive(Debug, Clone)]
pub struct EventNotice {
    pub task_id: String,
    pub conversation_id: String,
    pub cursor: i64,
}

fn store_error(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "command event store failed");
    CommandError::new(ErrorCode::ExecutionFailed, "command event store failed")
}

impl CommandService {
    pub fn subscribe_events(&self) -> broadcast::Receiver<EventNotice> {
        self.notices.subscribe()
    }

    /// Notifies subscribers of new events; readers fetch them by cursor, so
    /// a lagging or missed notice only delays a view.
    pub fn start_event_feed(self: &Arc<Self>) {
        let service = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last: Option<i64> = None;
            loop {
                let Some(service) = service.upgrade() else {
                    return;
                };
                match service.notify_new_events(last).await {
                    Ok(cursor) => last = Some(cursor),
                    Err(error) => tracing::warn!(%error, "command event feed failed"),
                }
                drop(service);
                tokio::time::sleep(FEED_POLL).await;
            }
        });
    }

    async fn notify_new_events(&self, after: Option<i64>) -> Result<i64, sqlx::Error> {
        let pool = self.tasks.pool();
        let Some(after) = after else {
            return sqlx::query_scalar("SELECT COALESCE(MAX(cursor), 0) FROM command_events")
                .fetch_one(pool)
                .await;
        };
        let rows = sqlx::query(
            "SELECT e.task_id, t.conversation_id, MAX(e.cursor) AS cursor FROM command_events e \
             JOIN command_tasks t ON t.id = e.task_id WHERE e.cursor > ? GROUP BY e.task_id",
        )
        .bind(after)
        .fetch_all(pool)
        .await?;
        let mut last = after;
        for row in rows {
            let cursor: i64 = row.get("cursor");
            last = last.max(cursor);
            let _ = self.notices.send(EventNotice {
                task_id: row.get("task_id"),
                conversation_id: row.get("conversation_id"),
                cursor,
            });
        }
        Ok(last)
    }

    async fn inspected_task(&self, task_id: &str) -> Result<Value, CommandError> {
        let row = sqlx::query(
            "SELECT t.id, t.project_id, t.conversation_id, t.run_id, t.state, t.version, \
             t.deadline_at, t.interrupted_at, r.trace_id FROM command_tasks t \
             LEFT JOIN runtime_runs r ON r.id = t.run_id WHERE t.id = ?",
        )
        .bind(task_id)
        .fetch_optional(self.tasks.pool())
        .await
        .map_err(store_error)?
        .ok_or_else(|| task_not_found(task_id))?;
        Ok(json!({
            "taskId": row.get::<String, _>("id"),
            "projectId": row.get::<String, _>("project_id"),
            "conversationId": row.get::<String, _>("conversation_id"),
            "runId": row.get::<String, _>("run_id"),
            "state": row.get::<String, _>("state"),
            "version": row.get::<i64, _>("version"),
            "deadlineAt": row.get::<String, _>("deadline_at"),
            "interruptedAt": row.get::<Option<String>, _>("interrupted_at"),
            "traceId": row.get::<Option<String>, _>("trace_id"),
        }))
    }

    /// Events of `task_id` strictly after `cursor`, oldest first; an empty
    /// page keeps the cursor.
    pub async fn task_events(
        &self,
        task_id: &str,
        cursor: i64,
        limit: Option<i64>,
    ) -> Result<Value, CommandError> {
        if cursor < 0 {
            return Err(CommandError::invalid("cursor must not be negative"));
        }
        let limit = limit.unwrap_or(PAGE_DEFAULT);
        if !(1..=PAGE_MAX).contains(&limit) {
            return Err(CommandError::invalid(format!(
                "limit must be between 1 and {PAGE_MAX}"
            )));
        }
        let task = self.inspected_task(task_id).await?;
        let rows = sqlx::query(
            "SELECT cursor, kind, execution_id, parent_execution_id, invocation_id, request_id, \
             command_id, state, detail, trace_id, span_id, created_at FROM command_events \
             WHERE task_id = ? AND cursor > ? ORDER BY cursor LIMIT ?",
        )
        .bind(task_id)
        .bind(cursor)
        .bind(limit + 1)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?;
        let more = rows.len() as i64 > limit;
        let mut events: Vec<Value> = rows
            .iter()
            .take(limit as usize)
            .map(|row| {
                json!({
                    "cursor": row.get::<i64, _>("cursor"),
                    "kind": row.get::<String, _>("kind"),
                    "executionId": row.get::<Option<String>, _>("execution_id"),
                    "parentExecutionId": row.get::<Option<String>, _>("parent_execution_id"),
                    "invocationId": row.get::<Option<String>, _>("invocation_id"),
                    "requestId": row.get::<Option<String>, _>("request_id"),
                    "commandId": row.get::<Option<String>, _>("command_id"),
                    "state": row.get::<Option<String>, _>("state"),
                    "detail": serde_json::from_str::<Value>(&row.get::<String, _>("detail"))
                        .unwrap_or_default(),
                    "traceId": row.get::<Option<String>, _>("trace_id"),
                    "spanId": row.get::<Option<String>, _>("span_id"),
                    "createdAt": row.get::<String, _>("created_at"),
                })
            })
            .collect();
        let next = events
            .last()
            .and_then(|event| event["cursor"].as_i64())
            .unwrap_or(cursor);
        let mut page = Value::Array(std::mem::take(&mut events));
        self.artifacts.redactor().redact_value(&mut page);
        Ok(json!({
            "taskId": task_id,
            "task": task,
            "events": page,
            "nextCursor": next,
            "hasMore": more,
        }))
    }

    /// One execution of `task_id` as `execution.get` describes it, with its
    /// parent, reconciliation history and trace span; readable in any task
    /// state.
    pub async fn inspect_execution(
        &self,
        task_id: &str,
        execution_id: &str,
        offsets: (u64, u64),
        max_bytes: Option<u64>,
    ) -> Result<Value, CommandError> {
        self.inspected_task(task_id).await?;
        let row = self.processes.store.owned(execution_id, task_id).await?;
        let max = max_bytes
            .unwrap_or(DETAIL_OUTPUT_MAX)
            .min(DETAIL_OUTPUT_MAX);
        let execution = self.processes.describe(&row, offsets, Some(max)).await?;
        let first = sqlx::query(
            "SELECT parent_execution_id, trace_id, span_id FROM command_events \
             WHERE execution_id = ? AND kind = 'execution.state' ORDER BY cursor LIMIT 1",
        )
        .bind(execution_id)
        .fetch_optional(self.tasks.pool())
        .await
        .map_err(store_error)?;
        let reconciliations = sqlx::query_scalar::<_, String>(
            "SELECT json_object('reconciliationId', id, 'disposition', disposition, \
             'outcome', outcome, 'resolver', resolver, 'priorState', prior_state, \
             'resultingState', resulting_state, 'evidence', json(evidence), 'cost', json(cost), \
             'note', note, 'createdAt', created_at) FROM command_execution_reconciliations \
             WHERE execution_id = ? ORDER BY created_at",
        )
        .bind(execution_id)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?
        .into_iter()
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .collect::<Vec<_>>();
        let invocation: String = row.get("invocation_id");
        let artifacts = sqlx::query_scalar::<_, String>(
            "SELECT json_object('artifactId', a.id, 'sha256', a.sha256, 'sizeBytes', a.size_bytes, \
             'mimeType', a.mime_type, 'producer', a.producer, 'displayName', a.display_name, \
             'state', a.state) FROM command_artifacts a WHERE a.task_id = ? AND (a.invocation_id = ? \
             OR a.invocation_id IN (SELECT invocation_id FROM command_script_calls \
             WHERE execution_id = ? AND invocation_id IS NOT NULL)) ORDER BY a.created_at",
        )
        .bind(task_id)
        .bind(&invocation)
        .bind(execution_id)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?
        .into_iter()
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .collect::<Vec<_>>();
        let mut view = json!({
            "taskId": task_id,
            "execution": execution,
            "parentExecutionId": first.as_ref().and_then(|r| r.get::<Option<String>, _>("parent_execution_id")),
            "trace": {
                "traceId": first.as_ref().and_then(|r| r.get::<Option<String>, _>("trace_id")),
                "spanId": first.as_ref().and_then(|r| r.get::<Option<String>, _>("span_id")),
            },
            "artifacts": artifacts,
            "reconciliations": reconciliations,
        });
        self.artifacts.redactor().redact_value(&mut view);
        Ok(view)
    }

    /// A bounded range of one of `task_id`'s artifacts.
    pub async fn inspect_artifact(
        &self,
        task_id: &str,
        artifact_id: &str,
        offset: Option<u64>,
        max_bytes: Option<u64>,
    ) -> Result<Value, CommandError> {
        self.inspected_task(task_id).await?;
        let artifact = self.artifacts.owned(task_id, artifact_id).await?;
        let mut page = content_page(&self.artifacts, artifact, offset, max_bytes).await?;
        page["taskId"] = json!(task_id);
        self.artifacts.redactor().redact_value(&mut page);
        Ok(page)
    }
}
