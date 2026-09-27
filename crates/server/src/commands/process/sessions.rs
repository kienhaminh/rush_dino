//! Session input and cancellation of one execution.
use std::{collections::HashMap, sync::Arc};

use rushdino_common::commands::{CommandError, ErrorCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row};

use super::{reason, ProcessService, TaskBinding, TERMINAL};

pub(crate) const INPUT_MAX: usize = 32 * 1024;
const SESSION_INPUT_MAX: i64 = 256 * 1024;
const SESSION_INPUTS_MAX: i64 = 1024;

/// One lock per session, so its inputs reach the Supervisor in sequence
/// order.
#[derive(Default)]
pub(super) struct Locks(std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);

impl Locks {
    fn get(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(id.to_owned())
            .or_default()
            .clone()
    }

    pub(super) fn forget(&self, id: &str) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id);
    }
}

fn session_not_found(execution_id: &str, session_id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::NotFound,
        "no session with this id is visible to the task",
    )
    .with_details(json!({"executionId": execution_id, "sessionId": session_id}))
}

fn closed(execution_id: &str, reason: &str) -> CommandError {
    if reason == reason::DEADLINE || reason == "expired" {
        return CommandError::new(ErrorCode::Expired, "the session reached its deadline")
            .with_details(json!({"executionId": execution_id, "reason": reason::DEADLINE}));
    }
    CommandError::new(
        ErrorCode::SessionClosed,
        "the session accepts no more input",
    )
    .with_details(json!({"executionId": execution_id, "reason": reason}))
}

/// Refuses input unless the session is running with stdin open.
fn open_session(execution_id: &str, row: &SqliteRow) -> Result<(), CommandError> {
    let state: String = row.get("state");
    if state != "running" {
        let reason: Option<String> = row.get("stop_reason");
        return Err(closed(execution_id, reason.as_deref().unwrap_or(&state)));
    }
    if row.get::<bool, _>("input_closed") {
        return Err(closed(execution_id, "input_closed"));
    }
    Ok(())
}

fn limit(execution_id: &str, name: &str, message: &str, detail: Value) -> CommandError {
    let mut details = json!({"executionId": execution_id, "limit": name});
    if let (Some(details), Some(extra)) = (details.as_object_mut(), detail.as_object()) {
        details.extend(extra.clone());
    }
    CommandError::new(ErrorCode::LimitExceeded, message).with_details(details)
}

fn unknown_delivery(execution_id: &str, sequence: i64, error: &str) -> CommandError {
    tracing::warn!(
        error,
        execution_id,
        sequence,
        "session input delivery unknown"
    );
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "the Supervisor did not acknowledge the input; it is resent under the same sequence before the next input",
    )
    .with_details(json!({"executionId": execution_id, "sequence": sequence, "state": "unknown"}))
}

impl ProcessService {
    /// Commits the input with its sequence, delivers any earlier input the
    /// Supervisor has not acknowledged, then this one.
    pub(crate) async fn input(
        &self,
        task: &TaskBinding,
        request_id: &str,
        (execution_id, session_id): (&str, &str),
        data: Vec<u8>,
        close: bool,
    ) -> Result<Value, CommandError> {
        let row = self.store.owned(execution_id, &task.task_id).await?;
        if row.get::<Option<String>, _>("session_id").as_deref() != Some(session_id) {
            return Err(session_not_found(execution_id, session_id));
        }
        let lock = self.sessions.get(execution_id);
        let _order = lock.lock().await;
        let row = self.store.owned(execution_id, &task.task_id).await?;
        open_session(execution_id, &row)?;
        if data.len() > INPUT_MAX {
            return Err(CommandError::new(
                ErrorCode::PayloadTooLarge,
                format!("one input is at most {INPUT_MAX} bytes"),
            )
            .with_details(
                json!({"executionId": execution_id, "bytes": data.len(), "max": INPUT_MAX}),
            ));
        }
        let (inputs, bytes) = self.store.input_totals(execution_id).await?;
        let size = i64::try_from(data.len()).unwrap_or(i64::MAX);
        if bytes + size > SESSION_INPUT_MAX {
            return Err(limit(
                execution_id,
                "session_input_bytes",
                "the session has received its maximum input",
                json!({"max": SESSION_INPUT_MAX, "used": bytes}),
            ));
        }
        if inputs >= SESSION_INPUTS_MAX {
            return Err(limit(
                execution_id,
                "session_inputs",
                "the session has received its maximum number of inputs",
                json!({"max": SESSION_INPUTS_MAX}),
            ));
        }
        for pending in self.store.pending_inputs(execution_id).await? {
            self.deliver_input(
                task,
                execution_id,
                (pending.sequence, &pending.data, &pending.sha256),
                pending.close,
            )
            .await?;
        }
        let sha256 = format!("{:x}", Sha256::digest(&data));
        let sequence = self
            .store
            .reserve_input(execution_id, request_id, &data, &sha256, close)
            .await?;
        let session = self
            .deliver_input(task, execution_id, (sequence, &data, &sha256), close)
            .await?;
        Ok(json!({
            "executionId": execution_id,
            "sessionId": session_id,
            "sequence": sequence,
            "bytes": data.len(),
            "sha256": sha256,
            "closed": close || session["closed"] == true,
            "state": "running",
        }))
    }

    /// Sends one committed input and settles it by the Supervisor's answer.
    async fn deliver_input(
        &self,
        task: &TaskBinding,
        execution_id: &str,
        (sequence, data, sha256): (i64, &[u8], &str),
        close: bool,
    ) -> Result<Value, CommandError> {
        let reply = match self.backend.supervisor(&task.task_id).await {
            Ok(supervisor) => {
                self.backend
                    .request(
                        &supervisor,
                        json!({
                            "type": "input",
                            "execution": execution_id,
                            "seq": sequence,
                            "sha256": sha256,
                            "data": hex::encode(data),
                            "close": close,
                        }),
                    )
                    .await
            }
            Err(error) => Err(error),
        };
        let reply = reply.map_err(|error| unknown_delivery(execution_id, sequence, &error))?;
        let Some(error) = reply["error"].as_str() else {
            self.store
                .settle_input(execution_id, sequence, true)
                .await?;
            return Ok(reply["session"].clone());
        };
        self.store
            .settle_input(execution_id, sequence, false)
            .await?;
        Err(match error {
            "saturated" => limit(
                execution_id,
                "input_queue",
                "the program is not reading its input; the queue is full",
                json!({"pendingBytes": reply["pendingBytes"]}),
            ),
            "closed" => closed(execution_id, reply["reason"].as_str().unwrap_or("closed")),
            other => unknown_delivery(execution_id, sequence, other),
        })
    }

    /// Requests the shared stop for an execution; a terminal execution is
    /// reported as it is.
    pub(crate) async fn cancel(
        &self,
        task: &TaskBinding,
        execution_id: &str,
        detail: Option<&str>,
    ) -> Result<Value, CommandError> {
        let row = self.store.owned(execution_id, &task.task_id).await?;
        let already = TERMINAL.contains(&row.get::<String, _>("state").as_str());
        if !already {
            self.stop(&task.task_id, execution_id, reason::CANCEL, detail)
                .await?;
        }
        let row = self.store.owned(execution_id, &task.task_id).await?;
        Ok(json!({
            "executionId": execution_id,
            "state": row.get::<String, _>("state"),
            "version": row.get::<i64, _>("version"),
            "stopReason": row.get::<Option<String>, _>("stop_reason"),
            "cleanup": row.get::<Option<String>, _>("cleanup"),
            "requestedAt": row.get::<Option<String>, _>("stop_requested_at"),
            "alreadyTerminal": already,
        }))
    }
}
