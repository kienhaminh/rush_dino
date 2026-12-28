use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex, MutexGuard},
    time::Duration,
};

use chrono::Utc;
use tokio::sync::oneshot;
use uuid::Uuid;

use rushdino_agent::{
    input_validation::{validate_input_spec, validate_input_values},
    ClientTask, ConversationCommitNotifier, InputRequest, InputRequestPayload, InputRequestResult,
    InputRequestStatus,
};
use rushdino_common::{AppError, Result};

const DEFAULT_INPUT_REQUEST_TIMEOUT: Duration = Duration::from_secs(1800);

struct PendingInputRequest {
    request: InputRequest,
    responder: oneshot::Sender<(InputRequestResult, Option<oneshot::Sender<()>>)>,
    generation: Uuid,
    claim: Option<(Uuid, Option<String>)>,
}

#[derive(Default)]
struct PendingRequests {
    entries: HashMap<String, PendingInputRequest>,
    revision: u64,
}

struct PendingGuard<'a> {
    pending: &'a StdMutex<PendingRequests>,
    request_id: String,
    conversation_id: String,
    generation: Uuid,
    notifier: Option<&'a Arc<ConversationCommitNotifier>>,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        let removed = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending
                .entries
                .get(&self.request_id)
                .is_some_and(|entry| entry.generation == self.generation)
            {
                pending.entries.remove(&self.request_id);
                pending.revision += 1;
                true
            } else {
                false
            }
        };
        if removed {
            if let Some(notifier) = self.notifier {
                notifier.notify_conversation(&self.conversation_id);
            }
        }
    }
}

pub struct InputRequestGate {
    pending: StdMutex<PendingRequests>,
    timeout: Duration,
    notifier: Option<Arc<ConversationCommitNotifier>>,
}

impl InputRequestGate {
    fn lock_pending(&self) -> MutexGuard<'_, PendingRequests> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self, conversation_id: &str) {
        if let Some(notifier) = &self.notifier {
            notifier.notify_conversation(conversation_id);
        }
    }

    #[cfg(test)]
    pub(crate) fn for_tests() -> Arc<Self> {
        Self::for_tests_with_timeout(DEFAULT_INPUT_REQUEST_TIMEOUT)
    }

    #[cfg(test)]
    pub(crate) fn for_tests_with_timeout(timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            pending: StdMutex::new(PendingRequests::default()),
            timeout,
            notifier: None,
        })
    }

    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: StdMutex::new(PendingRequests::default()),
            timeout: DEFAULT_INPUT_REQUEST_TIMEOUT,
            notifier: None,
        })
    }

    pub(crate) fn with_notifier(notifier: Arc<ConversationCommitNotifier>) -> Arc<Self> {
        Arc::new(Self {
            pending: StdMutex::new(PendingRequests::default()),
            timeout: DEFAULT_INPUT_REQUEST_TIMEOUT,
            notifier: Some(notifier),
        })
    }

    /// Requests user input under the caller's `request_id` so UI polling observes the same
    /// request identity.
    pub async fn request_input_as(
        &self,
        request_id: String,
        session_id: &str,
        conversation_id: &str,
        run_id: Option<&str>,
        payload: InputRequestPayload,
    ) -> Result<InputRequestResult> {
        let created_at = Utc::now();
        let request = InputRequest {
            request_id,
            agent_id: None,
            session_id: session_id.to_owned(),
            conversation_id: conversation_id.to_owned(),
            run_id: run_id.map(ToOwned::to_owned),
            payload,
            computer: None,
            paused: None,
            created_at: created_at.to_rfc3339(),
        };
        self.request_input(request).await
    }

    /// Puts `request` up for the user, as is, and waits for the answer.
    pub(crate) async fn request_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        validate_input_spec(&request.payload.spec)?;
        let request_id = request.request_id.clone();
        let conversation_id = request.conversation_id.clone();
        let (response_tx, response_rx) = oneshot::channel();

        let generation = Uuid::new_v4();
        {
            let mut pending = self.lock_pending();
            if pending.entries.contains_key(&request_id) {
                return Err(AppError::Conflict(
                    "An input request with this ID is already pending".into(),
                ));
            }
            pending.entries.insert(
                request_id.clone(),
                PendingInputRequest {
                    request,
                    responder: response_tx,
                    generation,
                    claim: None,
                },
            );
            pending.revision += 1;
        }
        self.notify(&conversation_id);

        let _guard = PendingGuard {
            pending: &self.pending,
            request_id: request_id.clone(),
            conversation_id,
            generation,
            notifier: self.notifier.as_ref(),
        };

        let response = tokio::time::timeout(self.timeout, response_rx)
            .await
            .map_err(|_| {
                AppError::Agent(format!(
                    "input request timed out after {}s",
                    self.timeout.as_secs()
                ))
            })?;
        let (result, ack) = response.map_err(|_| {
            AppError::Agent("input request failed: response channel dropped".to_owned())
        })?;
        if let Some(ack) = ack {
            let _ = ack.send(());
        }
        Ok(result)
    }

    pub fn has_pending(&self, request_id: &str) -> bool {
        self.lock_pending().entries.contains_key(request_id)
    }

    /// Atomically grant a computer request to one execution attempt. A repeat from the same
    /// claimant is a liveness check; removal of the pending entry also removes the claim.
    pub(crate) fn claim_computer(
        &self,
        request_id: &str,
        claim: Uuid,
        device_id: Option<String>,
    ) -> Result<ClientTask> {
        let mut pending = self.lock_pending();
        let entry = pending
            .entries
            .get_mut(request_id)
            .ok_or_else(|| AppError::NotFound(format!("input request '{request_id}' not found")))?;
        let task = entry.request.computer.clone().ok_or_else(|| {
            AppError::Conflict("input request is not a computer request".to_owned())
        })?;
        match &entry.claim {
            None => entry.claim = Some((claim, device_id)),
            Some((existing, device)) if *existing == claim && *device == device_id => {}
            Some(_) => {
                return Err(AppError::Conflict(
                    "input request already claimed".to_owned(),
                ))
            }
        }
        Ok(task)
    }

    pub(crate) fn live_snapshot_for_conversation(&self, id: &str) -> (u64, Vec<InputRequest>) {
        let pending = self.lock_pending();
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
        self.lock_pending().revision
    }

    pub fn list_pending(&self) -> Vec<InputRequest> {
        let mut pending: Vec<InputRequest> = self
            .lock_pending()
            .entries
            .values()
            .map(|entry| entry.request.clone())
            .collect();
        pending.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        pending
    }

    pub fn list_pending_for_conversation(&self, conversation_id: &str) -> Vec<InputRequest> {
        let mut pending: Vec<InputRequest> = self
            .lock_pending()
            .entries
            .values()
            .filter(|entry| entry.request.conversation_id == conversation_id)
            .map(|entry| entry.request.clone())
            .collect();
        pending.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        pending
    }

    /// Cancels every still-pending input request for `run_id` atomically without aborting on
    /// entries concurrently resolved by the operator.
    pub fn discard_for_run(&self, run_id: &str) {
        let removed: Vec<PendingInputRequest> = {
            let mut pending = self.lock_pending();
            let matching_ids: Vec<String> = pending
                .entries
                .iter()
                .filter(|(_, entry)| entry.request.run_id.as_deref() == Some(run_id))
                .map(|(id, _)| id.clone())
                .collect();
            if matching_ids.is_empty() {
                return;
            }
            pending.revision += 1;
            matching_ids
                .into_iter()
                .filter_map(|id| pending.entries.remove(&id))
                .collect()
        };
        for entry in removed {
            let conv_id = entry.request.conversation_id;
            let _ = entry
                .responder
                .send((InputRequestResult::cancelled(), None));
            self.notify(&conv_id);
        }
    }

    pub fn resolve(&self, request_id: &str, result: InputRequestResult) -> Result<InputRequest> {
        self.resolve_inner(request_id, result, None)
    }

    pub(crate) fn chat_candidates(&self, conversation_id: &str) -> Vec<(InputRequest, Uuid)> {
        self.lock_pending()
            .entries
            .values()
            .filter(|entry| entry.request.conversation_id == conversation_id)
            .map(|entry| (entry.request.clone(), entry.generation))
            .collect()
    }

    /// The waiter acknowledges receipt, so timing out after send cannot masquerade as success.
    pub(crate) async fn submit_chat_answer(
        &self,
        id: &str,
        generation: Uuid,
        result: InputRequestResult,
    ) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.resolve_inner(id, result, Some((generation, tx)))?;
        rx.await.map_err(|_| {
            AppError::Conflict("The question expired before receiving your answer".into())
        })
    }

    fn resolve_inner(
        &self,
        request_id: &str,
        result: InputRequestResult,
        delivery: Option<(Uuid, oneshot::Sender<()>)>,
    ) -> Result<InputRequest> {
        let (request, responder) = {
            let mut pending = self.lock_pending();
            let current = pending.entries.get(request_id).ok_or_else(|| {
                AppError::NotFound(format!("input request '{request_id}' not found"))
            })?;
            if delivery
                .as_ref()
                .is_some_and(|(generation, _)| *generation != current.generation)
            {
                return Err(AppError::Conflict("The question has changed".into()));
            }
            let spec = &current.request.payload.spec;
            if result.status == InputRequestStatus::Submitted {
                let values = result.values.as_ref().ok_or_else(|| {
                    AppError::Validation("submitted input request requires values".to_owned())
                })?;
                validate_input_values(spec, values)?;
            }
            let entry = pending.entries.remove(request_id).ok_or_else(|| {
                AppError::NotFound(format!("input request '{request_id}' not found"))
            })?;
            pending.revision += 1;
            (entry.request, entry.responder)
        };
        let sent = responder.send((result, delivery.map(|(_, ack)| ack)));
        self.notify(&request.conversation_id);
        sent.map_err(|_| AppError::Conflict("The question has expired".into()))?;
        Ok(request)
    }
}

#[cfg(test)]
#[path = "input_request_gate_tests.rs"]
mod tests;
