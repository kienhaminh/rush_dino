use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use chrono::Utc;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot, Mutex};
use uuid::Uuid;

use rushdino_agent::{
    approval_checkpoint::{self, ApprovalCheckpointStore},
    input_validation::{validate_input_spec, validate_input_values},
    InputRequest, InputRequestPayload, InputRequestResult, InputRequestStatus,
};
use rushdino_common::{AppError, Result};

const DEFAULT_INPUT_REQUEST_TIMEOUT: Duration = Duration::from_secs(1800);

enum InputWait {
    Question(Duration),
    Approval,
    ResumedApproval,
}

struct PendingInputRequest {
    request: InputRequest,
    responder: oneshot::Sender<InputRequestResult>,
    generation: Uuid,
}

#[derive(Default)]
struct PendingRequests {
    entries: HashMap<String, PendingInputRequest>,
    revision: u64,
}

struct PendingGuard<'a> {
    pending: &'a StdMutex<PendingRequests>,
    request_id: String,
    generation: Uuid,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        let mut pending = self.pending.lock().expect("pending requests lock poisoned");
        if pending
            .entries
            .get(&self.request_id)
            .is_some_and(|entry| entry.generation == self.generation)
        {
            pending.entries.remove(&self.request_id);
            pending.revision += 1;
        }
    }
}

pub struct InputRequestGate {
    sessions: Mutex<HashMap<String, mpsc::Sender<InputRequest>>>,
    pending: StdMutex<PendingRequests>,
    timeout: Duration,
    durable: Option<ApprovalCheckpointStore>,
    durable_lock: Mutex<()>,
}

impl InputRequestGate {
    pub fn new() -> Arc<Self> {
        Self::with_timeout(DEFAULT_INPUT_REQUEST_TIMEOUT)
    }

    pub fn with_timeout(timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            sessions: Mutex::new(HashMap::new()),
            pending: StdMutex::new(PendingRequests::default()),
            timeout,
            durable: None,
            durable_lock: Mutex::new(()),
        })
    }

    pub fn with_durable_store(pool: Arc<sqlx::SqlitePool>) -> Arc<Self> {
        Arc::new(Self {
            sessions: Mutex::new(HashMap::new()),
            pending: StdMutex::new(PendingRequests::default()),
            timeout: DEFAULT_INPUT_REQUEST_TIMEOUT,
            durable: Some(ApprovalCheckpointStore::new(pool)),
            durable_lock: Mutex::new(()),
        })
    }

    pub async fn register_session(&self, session_id: &str) -> mpsc::Receiver<InputRequest> {
        let (tx, rx) = mpsc::channel(64);
        self.sessions.lock().await.insert(session_id.to_owned(), tx);
        rx
    }

    pub async fn unregister_session(&self, session_id: &str) {
        self.sessions.lock().await.remove(session_id);
    }

    pub async fn request_input(
        &self,
        session_id: &str,
        conversation_id: &str,
        run_id: Option<&str>,
        payload: InputRequestPayload,
    ) -> Result<InputRequestResult> {
        self.request_input_as(
            Uuid::new_v4().to_string(),
            session_id,
            conversation_id,
            run_id,
            payload,
        )
        .await
    }

    /// Like `request_input`, under the caller's `request_id`, so a caller that records the
    /// request can name the one the user sees.
    pub async fn request_input_as(
        &self,
        request_id: String,
        session_id: &str,
        conversation_id: &str,
        run_id: Option<&str>,
        payload: InputRequestPayload,
    ) -> Result<InputRequestResult> {
        self.request_with_timeout(
            request_id,
            session_id,
            conversation_id,
            run_id,
            payload,
            InputWait::Question(self.timeout),
        )
        .await
    }

    pub async fn request_approval_as(
        &self,
        request_id: String,
        session_id: &str,
        conversation_id: &str,
        run_id: Option<&str>,
        payload: InputRequestPayload,
    ) -> Result<InputRequestResult> {
        let resume_request = approval_checkpoint::current()
            .and_then(|checkpoint| checkpoint.get("resume_request").cloned())
            .and_then(|value| serde_json::from_value::<InputRequest>(value).ok());
        if let (Some(_), Some(resume)) = (&self.durable, resume_request) {
            if resume.run_id.as_deref() == run_id {
                return self
                    .request_with_timeout(
                        resume.request_id,
                        session_id,
                        conversation_id,
                        run_id,
                        payload,
                        InputWait::ResumedApproval,
                    )
                    .await;
            }
        }
        self.request_with_timeout(
            request_id,
            session_id,
            conversation_id,
            run_id,
            payload,
            InputWait::Approval,
        )
        .await
    }

    async fn request_with_timeout(
        &self,
        request_id: String,
        session_id: &str,
        conversation_id: &str,
        run_id: Option<&str>,
        payload: InputRequestPayload,
        wait: InputWait,
    ) -> Result<InputRequestResult> {
        let (timeout, approval) = match wait {
            InputWait::Question(timeout) => (Some(timeout), false),
            InputWait::Approval => (None, true),
            InputWait::ResumedApproval => (None, false),
        };
        validate_input_spec(&payload.spec)?;
        let created_at = Utc::now();
        let request = InputRequest {
            request_id: request_id.clone(),
            session_id: session_id.to_owned(),
            conversation_id: conversation_id.to_owned(),
            run_id: run_id.map(ToOwned::to_owned),
            payload,
            created_at: created_at.to_rfc3339(),
        };
        let durable_guard = self.durable_lock.lock().await;
        if !approval && timeout.is_none() {
            if let Some(store) = &self.durable {
                if let Some(mut answer) = store.answer_for_request(&request_id).await? {
                    validate_approval_display(&request, &answer, None, true)?;
                    return if store.claim(&request_id).await?.is_some() {
                        answer.approval_view_receipt = None;
                        Ok(answer)
                    } else {
                        Err(AppError::Conflict("approval is no longer claimable".into()))
                    };
                }
            }
        }
        if approval {
            if let (Some(store), Some(checkpoint)) =
                (&self.durable, approval_checkpoint::snapshot())
            {
                store.publish(&request, &checkpoint).await?;
            }
        }
        let (response_tx, response_rx) = oneshot::channel();

        let generation = Uuid::new_v4();
        {
            let mut pending = self.pending.lock().expect("pending requests lock poisoned");
            pending.entries.insert(
                request_id.clone(),
                PendingInputRequest {
                    request: request.clone(),
                    responder: response_tx,
                    generation,
                },
            );
            pending.revision += 1;
        }

        let _guard = PendingGuard {
            pending: &self.pending,
            request_id: request_id.clone(),
            generation,
        };

        drop(durable_guard);
        let has_shell_approval = request
            .payload
            .approval
            .as_ref()
            .is_some_and(|approval| !approval.command.is_empty());

        if let Some(sender) = self.sessions.lock().await.get(session_id).cloned() {
            if sender.send(request).await.is_err() {
                tracing::warn!(
                    session_id = session_id,
                    "failed to deliver input request to live session"
                );
            }
        }

        let response = match timeout {
            Some(timeout) => tokio::time::timeout(timeout, response_rx)
                .await
                .map_err(|_| {
                    AppError::Agent(format!(
                        "input request timed out after {}s",
                        timeout.as_secs()
                    ))
                })?,
            None => response_rx.await,
        };
        let response = response.map_err(|_| {
            AppError::Agent("input request failed: response channel dropped".to_owned())
        })?;
        if self.durable.is_some()
            && has_shell_approval
            && response.status == InputRequestStatus::Submitted
            && response
                .values
                .as_ref()
                .and_then(|values| values["decision"].as_str())
                == Some("allow")
        {
            if let Some(mut frame) = approval_checkpoint::current() {
                if let Some(object) = frame.as_object_mut() {
                    object.remove("resume_request");
                    object.insert(
                        "active_shell".to_owned(),
                        serde_json::json!({"id": request_id}),
                    );
                }
                approval_checkpoint::update(frame);
            }
        }
        Ok(response)
    }

    pub async fn has_pending(&self, request_id: &str) -> bool {
        self.list_pending()
            .await
            .iter()
            .any(|request| request.request_id == request_id)
    }

    pub(crate) fn live_snapshot_for_conversation(&self, id: &str) -> (u64, Vec<InputRequest>) {
        let pending = self.pending.lock().expect("pending requests lock poisoned");
        (
            pending.revision,
            pending
                .entries
                .values()
                .filter(|entry| entry.request.conversation_id == id)
                .map(|entry| entry.request.clone())
                .collect(),
        )
    }

    pub(crate) fn live_revision(&self) -> u64 {
        self.pending
            .lock()
            .expect("pending requests lock poisoned")
            .revision
    }

    pub async fn list_pending(&self) -> Vec<InputRequest> {
        let mut pending: Vec<InputRequest> = self
            .pending
            .lock()
            .expect("pending requests lock poisoned")
            .entries
            .values()
            .map(|entry| entry.request.clone())
            .collect();
        if let Some(store) = &self.durable {
            match store.pending().await {
                Ok(restored) => {
                    for request in restored {
                        if !pending
                            .iter()
                            .any(|entry| entry.request_id == request.request_id)
                        {
                            pending.push(request);
                        }
                    }
                }
                Err(error) => tracing::error!(%error, "failed to list durable approval requests"),
            }
        }
        pending.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        pending
    }

    pub async fn list_pending_for_conversation(&self, conversation_id: &str) -> Vec<InputRequest> {
        let mut pending: Vec<_> = self
            .list_pending()
            .await
            .into_iter()
            .filter(|request| request.conversation_id == conversation_id)
            .collect();
        pending.reverse();
        pending
    }

    pub async fn find_pending_for_run(&self, run_id: &str) -> Option<InputRequest> {
        self.list_pending()
            .await
            .into_iter()
            .find(|request| request.run_id.as_deref() == Some(run_id))
    }

    pub async fn resolve(
        &self,
        request_id: &str,
        result: InputRequestResult,
    ) -> Result<InputRequest> {
        self.resolve_with_displayed_command(request_id, result, None)
            .await
    }

    pub async fn resolve_with_displayed_command(
        &self,
        request_id: &str,
        result: InputRequestResult,
        displayed_command: Option<&str>,
    ) -> Result<InputRequest> {
        self.resolve_inner(request_id, result, true, displayed_command)
            .await
    }

    async fn resolve_inner(
        &self,
        request_id: &str,
        result: InputRequestResult,
        validate: bool,
        displayed_command: Option<&str>,
    ) -> Result<InputRequest> {
        let _lock = self.durable_lock.lock().await;
        let live = self
            .pending
            .lock()
            .expect("pending requests lock poisoned")
            .entries
            .get(request_id)
            .map(|entry| entry.request.clone());
        let durable = if let Some(store) = &self.durable {
            store
                .pending()
                .await?
                .into_iter()
                .find(|request| request.request_id == request_id)
        } else {
            None
        };
        let has_live = live.is_some();
        if durable.is_none() {
            if let Some(store) = &self.durable {
                if store.contains(request_id).await? {
                    return Err(AppError::Conflict(format!(
                        "input request '{request_id}' is no longer pending"
                    )));
                }
            }
        }
        let request = durable
            .clone()
            .or(live)
            .ok_or_else(|| AppError::NotFound(format!("input request '{request_id}' not found")))?;
        if validate && result.status == InputRequestStatus::Submitted {
            let values = result.values.as_ref().ok_or_else(|| {
                AppError::Validation("submitted input request requires values".to_owned())
            })?;
            validate_input_values(&request.payload.spec, values)?;
        }
        let receipt = validate_approval_display(&request, &result, displayed_command, false)?;
        let mut stored_result = result.clone();
        stored_result.approval_view_receipt = receipt;
        if durable.is_some() {
            let store = self
                .durable
                .as_ref()
                .expect("durable request requires store");
            if !store.answer(request_id, &stored_result).await? {
                return Err(AppError::Conflict(format!(
                    "input request '{request_id}' is no longer pending"
                )));
            }
            if has_live && store.claim(request_id).await?.is_none() {
                return Err(AppError::Conflict(format!(
                    "input request '{request_id}' can no longer be claimed"
                )));
            }
        }
        let entry = {
            let mut pending = self.pending.lock().expect("pending requests lock poisoned");
            let entry = pending.entries.remove(request_id);
            if entry.is_some() {
                pending.revision += 1;
            }
            entry
        };
        if let Some(entry) = entry {
            let _ = entry.responder.send(result);
        }
        Ok(request)
    }

    /// Submits `values` read from a free-text chat reply. They skip the spec's validation:
    /// the asking agent interprets them.
    pub async fn answer_in_words(&self, request_id: &str, values: Value) -> Result<InputRequest> {
        self.resolve_inner(
            request_id,
            InputRequestResult::submitted(values),
            false,
            None,
        )
        .await
    }
}

fn validate_approval_display(
    request: &InputRequest,
    result: &InputRequestResult,
    displayed_command: Option<&str>,
    resumed: bool,
) -> Result<Option<String>> {
    if result.status != InputRequestStatus::Submitted
        || result
            .values
            .as_ref()
            .and_then(|values| values["decision"].as_str())
            != Some("allow")
    {
        return Ok(None);
    }
    let Some(approval) = &request.payload.approval else {
        return Ok(None);
    };
    if approval.command.is_empty() || approval.cwd.is_empty() {
        return Err(AppError::Validation(
            "The full shell action must be displayed before approval".into(),
        ));
    }
    let fully_described = request
        .payload
        .spec
        .description
        .as_deref()
        .is_some_and(|description| {
            description.contains(&approval.command) && description.contains(&approval.cwd)
        });
    if fully_described {
        return Ok(None);
    }
    let mut digest = Sha256::new();
    for value in [&request.request_id, &approval.command, &approval.cwd] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    let receipt = format!("{:x}", digest.finalize());
    let confirmed = if resumed {
        result.approval_view_receipt.as_deref() == Some(receipt.as_str())
    } else {
        displayed_command == Some(approval.command.as_str())
    };
    if !confirmed {
        return Err(AppError::Validation(
            "The full shell action must be displayed before approval".into(),
        ));
    }
    Ok(Some(receipt))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use rushdino_agent::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind, InputRequestPayload,
        InputRequestResult, InputRequestSpec,
    };

    use super::InputRequestGate;

    fn sample_spec() -> InputRequestSpec {
        InputRequestSpec {
            version: 1,
            columns: 1,
            kind: InputRequestKind::Question,
            title: "Project details".to_owned(),
            description: Some("Tell me about the target".to_owned()),
            submit_label: None,
            cancel_label: None,
            fields: vec![InputFieldSpec {
                name: "project_name".to_owned(),
                label: "Project name".to_owned(),
                description: Some("Used in the final summary".to_owned()),
                field_type: InputFieldType::Select,
                required: true,
                placeholder: None,
                default_value: None,
                min: None,
                max: None,
                min_length: None,
                max_length: None,
                options: vec![
                    InputFieldOption {
                        label: "RushDino".to_owned(),
                        value: "rushdino".to_owned(),
                    },
                    InputFieldOption {
                        label: "Gateway".to_owned(),
                        value: "gateway".to_owned(),
                    },
                ],
                section: None,
                visible_when: None,
            }],
            sections: Vec::new(),
        }
    }

    #[tokio::test]
    async fn request_is_delivered_and_resolves_with_submitted_values() {
        let gate = InputRequestGate::with_timeout(Duration::from_secs(1));
        let mut rx = gate.register_session("session-1").await;

        let gate_clone = gate.clone();
        let waiter = tokio::spawn(async move {
            gate_clone
                .request_input(
                    "session-1",
                    "conv-1",
                    Some("run-1"),
                    InputRequestPayload {
                        spec: sample_spec(),
                        approval: None,
                    },
                )
                .await
        });

        let request = rx.recv().await.expect("request should be emitted");
        assert_eq!(request.session_id, "session-1");
        assert_eq!(request.conversation_id, "conv-1");
        assert_eq!(request.run_id.as_deref(), Some("run-1"));
        assert_eq!(request.payload.spec.fields.len(), 1);

        let resolution = InputRequestResult::submitted(json!({
            "project_name": "rushdino"
        }));
        let resolved = gate
            .resolve(&request.request_id, resolution.clone())
            .await
            .expect("request should resolve");
        assert_eq!(resolved.request_id, request.request_id);

        let result = waiter
            .await
            .expect("waiter should complete")
            .expect("request should succeed");
        assert_eq!(result, resolution);
    }

    #[tokio::test]
    async fn request_survives_session_unregister_for_reload_recovery() {
        let gate = InputRequestGate::with_timeout(Duration::from_secs(1));
        let mut rx = gate.register_session("session-1").await;

        let gate_clone = gate.clone();
        let waiter = tokio::spawn(async move {
            gate_clone
                .request_input(
                    "session-1",
                    "conv-1",
                    Some("run-1"),
                    InputRequestPayload {
                        spec: sample_spec(),
                        approval: None,
                    },
                )
                .await
        });

        let request = rx.recv().await.expect("request should be emitted");
        gate.unregister_session("session-1").await;

        assert!(gate.has_pending(&request.request_id).await);

        let result = InputRequestResult::cancelled();
        gate.resolve(&request.request_id, result.clone())
            .await
            .expect("reload recovery should still resolve");

        let waited = waiter
            .await
            .expect("waiter should complete")
            .expect("request should succeed");
        assert_eq!(waited, result);
    }

    #[tokio::test]
    async fn request_times_out_when_unanswered() {
        let gate = InputRequestGate::with_timeout(Duration::from_millis(50));
        let before = gate.live_revision();

        let result = gate
            .request_input(
                "session-1",
                "conv-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: sample_spec(),
                    approval: None,
                },
            )
            .await;

        assert!(result.is_err());
        let (after, pending) = gate.live_snapshot_for_conversation("conv-1");
        assert!(pending.is_empty());
        assert_eq!(
            after,
            before + 2,
            "publication and timeout cleanup both advance the cursor"
        );
    }
}

#[cfg(test)]
#[path = "input_request_gate_tests.rs"]
mod contract_tests;
