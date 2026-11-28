use std::sync::Arc;

use rushdino_common::{AppError, Result};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

use crate::{system_broker::ShellApprovalDetails, InputRequest, InputRequestResult};

use super::{
    frame::{bump, current, frame_mut, update},
    frame_path,
    merge::{has_other_inflight_frame, merge_chains_checked, settle_claimed_frame},
};

#[derive(Clone)]
pub struct ApprovalCheckpointStore {
    pool: Arc<SqlitePool>,
}

pub struct OpenApproval {
    pub call_path: String,
    pub request: InputRequest,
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

pub(crate) fn read_request(request_json: &str, checkpoint: Option<&Value>) -> Result<InputRequest> {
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
        let call_path = frame_path().join("/");
        self.save_chain(run_id, checkpoint).await?;
        sqlx::query("INSERT INTO approval_requests (request_id, run_id, request_json, answer_json, checkpoint_json, call_path, state) VALUES (?, ?, ?, NULL, ?, ?, 'pending') ON CONFLICT(request_id) DO UPDATE SET request_json=excluded.request_json, checkpoint_json=excluded.checkpoint_json, call_path=excluded.call_path, answer_json=NULL, state='pending'")
            .bind(&request.request_id).bind(run_id).bind(&request_json).bind(&checkpoint_json).bind(&call_path).execute(&*self.pool).await?;
        // One legacy row remains for readers that still name approval_checkpoints.
        // A second command inserts its own approval_requests row and must not
        // replace the first request's identity.
        sqlx::query("INSERT INTO approval_checkpoints (run_id, request_id, checkpoint_json, request_json, state) VALUES (?, ?, ?, ?, 'pending') ON CONFLICT(run_id) DO UPDATE SET checkpoint_json=excluded.checkpoint_json")
            .bind(run_id).bind(&request.request_id).bind(&checkpoint_json).bind(&request_json).execute(&*self.pool).await?;
        Ok(())
    }

    pub async fn save_chain(&self, run_id: &str, checkpoint: &Value) -> Result<()> {
        let mut tx = rushdino_common::timing::begin(&self.pool, "checkpoint_save", true).await?;
        let body = rushdino_common::timing::Stage::new("checkpoint_save", "body");
        let existing: Option<String> =
            sqlx::query_scalar("SELECT checkpoint_json FROM turn_checkpoints WHERE run_id=?")
                .bind(run_id)
                .fetch_optional(&mut *tx)
                .await?;
        let mut merged: Value = existing
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(json_error)?
            .unwrap_or_else(|| serde_json::json!({}));
        let managed_only = merged.get("engine").is_none()
            && (merged.get("managed_commands").is_some()
                || (checkpoint.get("managed_commands").is_some()
                    && checkpoint.get("engine").is_none()));
        merge_chains_checked(&mut merged, checkpoint)?;
        let ended: bool = sqlx::query_scalar(
            "SELECT state IN ('completed','failed','aborted') OR abort_requested=1 FROM runtime_runs WHERE id=?",
        )
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(false);
        if ended {
            match crate::managed_commands::unresolved_checkpoint(run_id, &merged)? {
                Some(retained) => merged = retained,
                None => {
                    sqlx::query("DELETE FROM turn_checkpoints WHERE run_id=?")
                        .bind(run_id)
                        .execute(&mut *tx)
                        .await?;
                    body.finish();
                    rushdino_common::timing::measure("checkpoint_save", "commit", tx.commit())
                        .await?;
                    return Ok(());
                }
            }
        } else if managed_only {
            merged = serde_json::json!({"run_id": run_id, "managed_commands": merged["managed_commands"]});
        }
        let json = serde_json::to_string(&merged).map_err(json_error)?;
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO turn_checkpoints (run_id, checkpoint_json, updated_at) VALUES (?, ?, ?) ON CONFLICT(run_id) DO UPDATE SET checkpoint_json=excluded.checkpoint_json, updated_at=excluded.updated_at")
            .bind(run_id).bind(json).bind(now).execute(&mut *tx).await?;
        body.finish();
        rushdino_common::timing::measure("checkpoint_save", "commit", tx.commit()).await?;
        Ok(())
    }

    pub async fn delete_chain(&self, run_id: &str) -> Result<()> {
        let mut tx = rushdino_common::timing::begin(&self.pool, "checkpoint_delete", true).await?;
        let body = rushdino_common::timing::Stage::new("checkpoint_delete", "body");
        let saved: Option<String> =
            sqlx::query_scalar("SELECT checkpoint_json FROM turn_checkpoints WHERE run_id=?")
                .bind(run_id)
                .fetch_optional(&mut *tx)
                .await?;
        let retained = saved
            .map(|raw| {
                let checkpoint: Value = serde_json::from_str(&raw).map_err(json_error)?;
                crate::managed_commands::unresolved_checkpoint(run_id, &checkpoint)
            })
            .transpose()?
            .flatten();
        if let Some(retained) = retained {
            // Never merge a finished turn's engine/ReAct continuation back into this marker.
            let json = serde_json::to_string(&retained).map_err(json_error)?;
            sqlx::query(
                "UPDATE turn_checkpoints SET checkpoint_json=?, updated_at=? WHERE run_id=?",
            )
            .bind(json)
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(run_id)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query("DELETE FROM turn_checkpoints WHERE run_id=?")
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
        }
        body.finish();
        rushdino_common::timing::measure("checkpoint_delete", "commit", tx.commit()).await?;
        Ok(())
    }

    pub async fn chain_for_run(&self, run_id: &str) -> Result<Option<Value>> {
        let mut connection =
            rushdino_common::timing::measure("checkpoint_read", "acquire", self.pool.acquire())
                .await?;
        let execute = rushdino_common::timing::Stage::new("checkpoint_read", "execute");
        let row: Option<String> =
            sqlx::query_scalar("SELECT checkpoint_json FROM turn_checkpoints WHERE run_id=?")
                .bind(run_id)
                .fetch_optional(&mut *connection)
                .await?;
        execute.finish();
        drop(connection);
        row.map(|raw| serde_json::from_str(&raw).map_err(json_error))
            .transpose()
    }

    pub async fn open_approvals(&self, run_id: &str) -> Result<Vec<OpenApproval>> {
        let rows = sqlx::query("SELECT request_json, checkpoint_json, call_path FROM approval_requests WHERE run_id=? AND state IN ('pending','answered') ORDER BY request_id")
            .bind(run_id).fetch_all(&*self.pool).await?;
        rows.iter()
            .map(|row| {
                let checkpoint = serde_json::from_str(row.get::<&str, _>("checkpoint_json")).ok();
                Ok(OpenApproval {
                    call_path: row.get("call_path"),
                    request: read_request(row.get("request_json"), checkpoint.as_ref())?,
                })
            })
            .collect()
    }

    pub async fn pending(&self) -> Result<Vec<InputRequest>> {
        let rows = sqlx::query("SELECT a.request_json, a.checkpoint_json FROM approval_requests a JOIN runtime_runs r ON r.id=a.run_id WHERE a.state='pending' AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted')")
            .fetch_all(&*self.pool).await?;
        rows.iter()
            .map(|row| {
                let checkpoint = serde_json::from_str(row.get::<&str, _>("checkpoint_json")).ok();
                read_request(row.get("request_json"), checkpoint.as_ref())
            })
            .collect()
    }

    /// Only settle a claim when no other framed work can require recovery.
    pub async fn abandoned_claims(&self) -> Result<Vec<String>> {
        let rows = sqlx::query("SELECT r.id, t.checkpoint_json FROM runtime_runs r JOIN turn_checkpoints t ON t.run_id=r.id WHERE r.state NOT IN ('completed','failed','aborted') AND r.abort_requested=0 AND NOT EXISTS (SELECT 1 FROM approval_requests a WHERE a.run_id=r.id AND a.state IN ('pending','answered')) AND NOT EXISTS (SELECT 1 FROM durable_shells d WHERE d.run_id=r.id OR d.id IN (SELECT value FROM json_tree(t.checkpoint_json) WHERE key='id' AND path LIKE '%active_shell%'))")
            .fetch_all(&*self.pool).await?;
        let mut abandoned = Vec::new();
        for row in rows {
            let id: String = row.get("id");
            let claims = sqlx::query("SELECT request_id, checkpoint_json, call_path FROM approval_requests WHERE run_id=? AND state='claimed' ORDER BY request_id")
                .bind(&id).fetch_all(&*self.pool).await?;
            if claims.len() != 1 {
                continue;
            }
            let claim_id: String = claims[0].get("request_id");
            let call_path: String = claims[0].get("call_path");
            let claim: Value =
                serde_json::from_str(claims[0].get("checkpoint_json")).map_err(json_error)?;
            let mut saved: Value =
                serde_json::from_str(row.get("checkpoint_json")).map_err(json_error)?;
            let mut merged = serde_json::json!({});
            merge_chains_checked(&mut merged, &claim)?;
            if merged == saved && !has_other_inflight_frame(&saved, &claim_id) {
                if settle_claimed_frame(&mut saved, &call_path, &claim_id) {
                    let json = serde_json::to_string(&saved).map_err(json_error)?;
                    let now = chrono::Utc::now().to_rfc3339();
                    sqlx::query("UPDATE turn_checkpoints SET checkpoint_json=?, updated_at=? WHERE run_id=?")
                        .bind(&json)
                        .bind(&now)
                        .bind(&id)
                        .execute(&*self.pool)
                        .await?;
                    sqlx::query(
                        "UPDATE approval_requests SET checkpoint_json=? WHERE request_id=?",
                    )
                    .bind(&json)
                    .bind(&claim_id)
                    .execute(&*self.pool)
                    .await?;
                    sqlx::query(
                        "UPDATE approval_checkpoints SET checkpoint_json=? WHERE request_id=?",
                    )
                    .bind(&json)
                    .bind(&claim_id)
                    .execute(&*self.pool)
                    .await?;
                }
                abandoned.push(id);
            }
        }
        Ok(abandoned)
    }

    pub async fn resumable(&self) -> Result<Vec<(String, Value, Option<InputRequest>)>> {
        // Evidence-only turns have no authorized continuation. Resolve the interrupted
        // owner at startup, retaining its uncertainty rather than replaying tools.
        let now = chrono::Utc::now().to_rfc3339();
        let evidence_only: Vec<String> = sqlx::query_scalar(
            "UPDATE runtime_runs SET state=CASE WHEN abort_requested=1 THEN 'aborted' ELSE 'failed' END,error='server restarted before the managed command owner finished',reason='server restarted before the managed command owner finished',completed_at=?,updated_at=? \
             WHERE state NOT IN ('completed','failed','aborted') \
             AND EXISTS (SELECT 1 FROM turn_checkpoints t WHERE t.run_id=runtime_runs.id AND \
                 CASE WHEN json_valid(t.checkpoint_json) THEN json_type(t.checkpoint_json,'$.managed_commands') IS NOT NULL AND json_type(t.checkpoint_json,'$.engine') IS NULL ELSE 1 END) \
             RETURNING id",
        )
        .bind(&now).bind(&now).fetch_all(&*self.pool).await?;
        for run_id in evidence_only {
            if self.delete_chain(&run_id).await.is_err() {
                tracing::warn!(%run_id, "startup retained invalid managed command evidence unchanged");
            }
        }
        let rows = sqlx::query(
            "SELECT r.id AS run_id, COALESCE(t.checkpoint_json, a.checkpoint_json) AS checkpoint_json, a.request_json \
             FROM runtime_runs r \
             LEFT JOIN turn_checkpoints t ON t.run_id=r.id \
             LEFT JOIN approval_requests a ON a.run_id=r.id AND a.state IN ('pending','answered') \
             WHERE r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted') \
               AND (t.run_id IS NOT NULL OR a.request_id IS NOT NULL) \
             ORDER BY r.id, a.request_id",
        )
        .fetch_all(&*self.pool)
        .await?;
        let abandoned: std::collections::HashSet<_> =
            self.abandoned_claims().await?.into_iter().collect();
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in &rows {
            let run_id: String = row.get("run_id");
            if abandoned.contains(&run_id) || !seen.insert(run_id.clone()) {
                continue;
            }
            let raw: Option<String> = row.try_get("checkpoint_json")?;
            let Some(raw) = raw else { continue };
            let checkpoint: Value = serde_json::from_str(&raw).map_err(json_error)?;
            let request = row
                .try_get::<Option<String>, _>("request_json")
                .ok()
                .flatten()
                .map(|request| read_request(&request, Some(&checkpoint)))
                .transpose()?;
            out.push((run_id, checkpoint, request));
        }
        Ok(out)
    }

    pub async fn for_run(&self, run_id: &str) -> Result<Option<(Value, InputRequest)>> {
        let chain = self.chain_for_run(run_id).await?;
        let row = sqlx::query("SELECT request_json, checkpoint_json FROM approval_requests WHERE run_id=? AND state IN ('pending','answered') ORDER BY request_id LIMIT 1")
            .bind(run_id).fetch_optional(&*self.pool).await?;
        match (chain, row) {
            (Some(checkpoint), Some(row)) => {
                let saved = serde_json::from_str(row.get("checkpoint_json")).ok();
                let request = read_request(row.get("request_json"), saved.as_ref())?;
                Ok(Some((checkpoint, request)))
            }
            (Some(_), None) => Ok(None),
            (None, Some(row)) => {
                let checkpoint: Value =
                    serde_json::from_str(row.get("checkpoint_json")).map_err(json_error)?;
                let request = read_request(row.get("request_json"), Some(&checkpoint))?;
                Ok(Some((checkpoint, request)))
            }
            (None, None) => Ok(None),
        }
    }

    pub async fn contains(&self, request_id: &str) -> Result<bool> {
        let found: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM approval_requests WHERE request_id=? UNION SELECT 1 FROM approval_checkpoints WHERE request_id=?)",
        )
        .bind(request_id)
        .bind(request_id)
        .fetch_one(&*self.pool)
        .await?;
        Ok(found != 0)
    }

    pub async fn answer(&self, request_id: &str, answer: &InputRequestResult) -> Result<bool> {
        let answer = serde_json::to_string(answer).map_err(json_error)?;
        let alive = "EXISTS (SELECT 1 FROM runtime_runs r WHERE r.id=approval_requests.run_id AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted'))";
        let result = sqlx::query(&format!("UPDATE approval_requests SET state='answered', answer_json=? WHERE request_id=? AND state='pending' AND {alive}"))
            .bind(&answer).bind(request_id).execute(&*self.pool).await?;
        sqlx::query("UPDATE approval_checkpoints SET state='answered', answer_json=? WHERE request_id=? AND state='pending'")
            .bind(&answer).bind(request_id).execute(&*self.pool).await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn answer_for_request(&self, request_id: &str) -> Result<Option<InputRequestResult>> {
        let row = sqlx::query("SELECT answer_json FROM approval_requests WHERE request_id=? AND state IN ('answered','claimed')")
            .bind(request_id).fetch_optional(&*self.pool).await?;
        row.map(|row| serde_json::from_str(row.get("answer_json")).map_err(json_error))
            .transpose()
    }

    pub async fn claim(&self, request_id: &str) -> Result<Option<ClaimedApproval>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let result = sqlx::query("UPDATE approval_requests SET state='claimed' WHERE request_id=? AND state='answered' AND EXISTS (SELECT 1 FROM runtime_runs r WHERE r.id=approval_requests.run_id AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted'))")
            .bind(request_id).execute(&mut *tx).await?;
        if result.rows_affected() == 0 {
            tx.commit().await?;
            return Ok(None);
        }
        sqlx::query("UPDATE approval_checkpoints SET state='claimed' WHERE request_id=? AND state='answered'")
            .bind(request_id).execute(&mut *tx).await?;
        let row = sqlx::query("SELECT run_id, request_json, checkpoint_json, answer_json, call_path FROM approval_requests WHERE request_id=?").bind(request_id).fetch_one(&mut *tx).await?;
        let call_path: String = row.get("call_path");
        let checkpoint: Value =
            serde_json::from_str(row.get("checkpoint_json")).map_err(json_error)?;
        let mut claimed = ClaimedApproval {
            run_id: row.get("run_id"),
            request: read_request(row.get("request_json"), Some(&checkpoint))?,
            checkpoint,
            answer: serde_json::from_str(row.get("answer_json")).map_err(json_error)?,
        };
        if claimed.answer.status == crate::system_broker::InputRequestStatus::Submitted
            && claimed
                .answer
                .values
                .as_ref()
                .and_then(|values| values["decision"].as_str())
                == Some("allow")
        {
            if let Some(approval) = claimed
                .request
                .payload
                .approval
                .as_ref()
                .filter(|approval| !approval.command.is_empty())
            {
                let now = chrono::Utc::now().to_rfc3339();
                sqlx::query("INSERT INTO shell_inflight (id, run_id, conversation_id, command, cwd, state, created_at) VALUES (?, ?, ?, ?, ?, 'running', ?) ON CONFLICT(id) DO NOTHING")
                    .bind(request_id)
                    .bind(&claimed.run_id)
                    .bind(&claimed.request.conversation_id)
                    .bind(&approval.command)
                    .bind(&approval.cwd)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                let existing: Option<String> = sqlx::query_scalar(
                    "SELECT checkpoint_json FROM turn_checkpoints WHERE run_id=?",
                )
                .bind(&claimed.run_id)
                .fetch_optional(&mut *tx)
                .await?;
                let mut merged = existing
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_error)?
                    .unwrap_or_else(|| serde_json::json!({}));
                merge_chains_checked(&mut merged, &claimed.checkpoint)?;
                let path: Vec<String> = call_path
                    .split('/')
                    .filter(|key| !key.is_empty())
                    .map(str::to_owned)
                    .collect();
                let frame = frame_mut(&mut merged, &path);
                if let Some(object) = frame.as_object_mut() {
                    object.remove("resume_request");
                    object.insert(
                        "active_shell".to_owned(),
                        serde_json::json!({"id": request_id}),
                    );
                }
                bump(frame);
                if !path.is_empty() {
                    bump(&mut merged);
                }
                let json = serde_json::to_string(&merged).map_err(json_error)?;
                sqlx::query("INSERT INTO turn_checkpoints (run_id, checkpoint_json, updated_at) VALUES (?, ?, ?) ON CONFLICT(run_id) DO UPDATE SET checkpoint_json=excluded.checkpoint_json, updated_at=excluded.updated_at")
                    .bind(&claimed.run_id)
                    .bind(&json)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE approval_requests SET checkpoint_json=? WHERE request_id=?")
                    .bind(&json)
                    .bind(request_id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE approval_checkpoints SET checkpoint_json=? WHERE request_id=?")
                    .bind(&json)
                    .bind(request_id)
                    .execute(&mut *tx)
                    .await?;
                claimed.checkpoint = merged;
            }
        }
        tx.commit().await?;
        if claimed.answer.status == crate::system_broker::InputRequestStatus::Submitted
            && claimed
                .answer
                .values
                .as_ref()
                .and_then(|values| values["decision"].as_str())
                == Some("allow")
            && claimed
                .request
                .payload
                .approval
                .as_ref()
                .is_some_and(|approval| !approval.command.is_empty())
        {
            if let Some(mut frame) = current() {
                if let Some(object) = frame.as_object_mut() {
                    object.remove("resume_request");
                    object.insert(
                        "active_shell".to_owned(),
                        serde_json::json!({"id": request_id}),
                    );
                }
                update(frame);
            }
        }
        Ok(Some(claimed))
    }
}
