use std::{
    future::Future,
    sync::{Arc, Mutex},
};

use rushdino_common::{AppError, Result};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

use crate::{system_broker::ShellApprovalDetails, InputRequest, InputRequestResult};

tokio::task_local! { static CHECKPOINT: Mutex<Value>; }

pub async fn scope<F: Future>(checkpoint: Value, future: F) -> F::Output {
    CHECKPOINT.scope(Mutex::new(checkpoint), future).await
}

pub fn current() -> Option<Value> {
    CHECKPOINT
        .try_with(|value| value.lock().expect("checkpoint lock poisoned").clone())
        .ok()
}

pub fn update(checkpoint: Value) -> bool {
    CHECKPOINT
        .try_with(|value| *value.lock().expect("checkpoint lock poisoned") = checkpoint)
        .is_ok()
}

/// Embed the suspended leaf in every saved caller frame before persisting the root.
pub fn snapshot() -> Option<Value> {
    let mut frame = current()?;
    while let Some(mut parent) = frame.as_object_mut()?.remove("__parent") {
        let key = frame.as_object_mut()?.remove("__key")?.as_str()?.to_owned();
        parent["react"]["children"][key] = frame;
        frame = parent;
    }
    Some(frame)
}

pub fn child_metadata() -> Option<Value> {
    let parent = current()?;
    let key = parent["active_call"].as_str()?;
    parent["react"]["children"][key].get("metadata").cloned()
}

pub async fn child_scope<F: Future>(metadata: Value, future: F) -> F::Output {
    let Some(mut parent) = current() else {
        return future.await;
    };
    let key = parent["active_call"]
        .as_str()
        .expect("delegate tool frame")
        .to_owned();
    let mut child = parent["react"]["children"]
        .get(&key)
        .cloned()
        .unwrap_or_else(|| serde_json::json!({"metadata":metadata}));
    child["engine"] = parent["engine"].clone();
    if let Some(request) = parent.get("resume_request") {
        child["resume_request"] = request.clone();
    }
    child["__key"] = Value::String(key.clone());
    child["__parent"] = parent.clone();
    let (result, mut child) = scope(child, async {
        let result = future.await;
        (result, current().expect("delegate checkpoint scope"))
    })
    .await;
    if child.get("resume_request").is_none() {
        parent
            .as_object_mut()
            .expect("parent frame")
            .remove("resume_request");
    }
    child
        .as_object_mut()
        .expect("child frame")
        .remove("__parent");
    child.as_object_mut().expect("child frame").remove("__key");
    parent["react"]["children"][key] = child;
    update(parent);
    result
}

#[derive(Clone)]
pub struct ApprovalCheckpointStore {
    pool: Arc<SqlitePool>,
}

pub struct ClaimedApproval {
    pub run_id: String,
    pub request: InputRequest,
    pub checkpoint: Value,
    pub answer: InputRequestResult,
}

fn json_error(error: serde_json::Error) -> AppError {
    AppError::Agent(format!("invalid approval checkpoint: {error}"))
}

// Every row in this store is a durable shell approval, never a generic question.
fn recover_legacy_action(request: &mut InputRequest, checkpoint: Option<&Value>) {
    if request.payload.approval.is_some() {
        return;
    }
    let mut frame = checkpoint;
    while let Some(child) = frame.and_then(|value| {
        let active = value.get("active_call")?.as_str()?;
        value.get("react")?.get("children")?.get(active)
    }) {
        frame = Some(child);
    }
    let action = frame
        .and_then(|value| value.get("launch"))
        .and_then(|launch| {
            let command = launch.get("command")?.as_str().filter(|s| !s.is_empty())?;
            let cwd = launch.get("cwd")?.as_str().filter(|s| !s.is_empty())?;
            launch
                .get("workspace")?
                .as_str()
                .filter(|s| !s.is_empty())?;
            launch.get("scope")?;
            Some(ShellApprovalDetails {
                command: command.to_owned(),
                cwd: cwd.to_owned(),
                summary: None,
            })
        });
    request.payload.approval = Some(action.unwrap_or_else(|| ShellApprovalDetails {
        command: String::new(),
        cwd: String::new(),
        summary: Some("Action details are unavailable; this request cannot be approved.".into()),
    }));
}

fn read_request(request_json: &str, checkpoint: Option<&Value>) -> Result<InputRequest> {
    let mut request: InputRequest = serde_json::from_str(request_json).map_err(json_error)?;
    recover_legacy_action(&mut request, checkpoint);
    Ok(request)
}

impl ApprovalCheckpointStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    pub async fn publish(&self, request: &InputRequest, checkpoint: &Value) -> Result<()> {
        let run_id = request
            .run_id
            .as_deref()
            .ok_or_else(|| AppError::Validation("durable approval requires a run id".into()))?;
        let request_json = serde_json::to_string(request).map_err(json_error)?;
        let checkpoint_json = serde_json::to_string(checkpoint).map_err(json_error)?;
        sqlx::query("INSERT INTO approval_checkpoints (run_id, request_id, checkpoint_json, request_json, state) VALUES (?, ?, ?, ?, 'pending') ON CONFLICT(run_id) DO UPDATE SET request_id=excluded.request_id, checkpoint_json=excluded.checkpoint_json, request_json=excluded.request_json, answer_json=NULL, state='pending'")
            .bind(run_id).bind(&request.request_id).bind(checkpoint_json).bind(request_json).execute(&*self.pool).await?;
        Ok(())
    }

    pub async fn pending(&self) -> Result<Vec<InputRequest>> {
        let rows = sqlx::query("SELECT a.request_json, a.checkpoint_json FROM approval_checkpoints a JOIN runtime_runs r ON r.id=a.run_id WHERE a.state='pending' AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted')")
            .fetch_all(&*self.pool).await?;
        rows.iter()
            .map(|row| {
                let checkpoint = serde_json::from_str(row.get::<&str, _>("checkpoint_json")).ok();
                read_request(row.get("request_json"), checkpoint.as_ref())
            })
            .collect()
    }

    pub async fn resumable(&self) -> Result<Vec<(String, Value, InputRequest)>> {
        let rows = sqlx::query("SELECT a.run_id, a.checkpoint_json, a.request_json FROM approval_checkpoints a JOIN runtime_runs r ON r.id=a.run_id WHERE a.state IN ('pending','answered') AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted')")
            .fetch_all(&*self.pool).await?;
        rows.iter()
            .map(|row| {
                let checkpoint: Value =
                    serde_json::from_str(row.get("checkpoint_json")).map_err(json_error)?;
                let request = read_request(row.get("request_json"), Some(&checkpoint))?;
                Ok((row.get("run_id"), checkpoint, request))
            })
            .collect()
    }

    pub async fn for_run(&self, run_id: &str) -> Result<Option<(Value, InputRequest)>> {
        let row = sqlx::query("SELECT checkpoint_json, request_json FROM approval_checkpoints WHERE run_id=? AND state IN ('pending','answered')")
            .bind(run_id).fetch_optional(&*self.pool).await?;
        row.map(|row| {
            let checkpoint: Value =
                serde_json::from_str(row.get("checkpoint_json")).map_err(json_error)?;
            let request = read_request(row.get("request_json"), Some(&checkpoint))?;
            Ok((checkpoint, request))
        })
        .transpose()
    }

    pub async fn contains(&self, request_id: &str) -> Result<bool> {
        let found: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM approval_checkpoints WHERE request_id=?)",
        )
        .bind(request_id)
        .fetch_one(&*self.pool)
        .await?;
        Ok(found != 0)
    }

    pub async fn answer(&self, request_id: &str, answer: &InputRequestResult) -> Result<bool> {
        let answer = serde_json::to_string(answer).map_err(json_error)?;
        let result = sqlx::query("UPDATE approval_checkpoints SET state='answered', answer_json=? WHERE request_id=? AND state='pending' AND EXISTS (SELECT 1 FROM runtime_runs r WHERE r.id=approval_checkpoints.run_id AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted'))")
            .bind(answer).bind(request_id).execute(&*self.pool).await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn answer_for_request(&self, request_id: &str) -> Result<Option<InputRequestResult>> {
        let row = sqlx::query("SELECT answer_json FROM approval_checkpoints WHERE request_id=? AND state IN ('answered','claimed')")
            .bind(request_id).fetch_optional(&*self.pool).await?;
        row.map(|row| serde_json::from_str(row.get("answer_json")).map_err(json_error))
            .transpose()
    }

    pub async fn claim(&self, request_id: &str) -> Result<Option<ClaimedApproval>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let result = sqlx::query("UPDATE approval_checkpoints SET state='claimed' WHERE request_id=? AND state='answered' AND EXISTS (SELECT 1 FROM runtime_runs r WHERE r.id=approval_checkpoints.run_id AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted'))")
            .bind(request_id).execute(&mut *tx).await?;
        if result.rows_affected() == 0 {
            tx.commit().await?;
            return Ok(None);
        }
        let row = sqlx::query("SELECT run_id, request_json, checkpoint_json, answer_json FROM approval_checkpoints WHERE request_id=?").bind(request_id).fetch_one(&mut *tx).await?;
        let checkpoint: Value =
            serde_json::from_str(row.get("checkpoint_json")).map_err(json_error)?;
        let claimed = ClaimedApproval {
            run_id: row.get("run_id"),
            request: read_request(row.get("request_json"), Some(&checkpoint))?,
            checkpoint,
            answer: serde_json::from_str(row.get("answer_json")).map_err(json_error)?,
        };
        tx.commit().await?;
        Ok(Some(claimed))
    }
}
