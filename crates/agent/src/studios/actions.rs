//! Studio actions in flight: an agent's call waits here until the page that
//! hosts the Studio session claims it, runs it in the app and posts the
//! result. Actions exist only while that page is open (ADR 0035).
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

/// Prefix of the error an agent gets when no page hosts the session.
pub const UNAVAILABLE: &str = "studio_unavailable";
/// A page that has not polled for this long no longer hosts the session.
const OPEN_FOR: Duration = Duration::from_secs(10);
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

type Outcome = std::result::Result<Value, String>;

#[derive(Default)]
struct Session {
    seen: Option<Instant>,
    queued: Vec<ActionCall>,
    waiting: HashMap<String, oneshot::Sender<Outcome>>,
}

pub struct StudioActionGate {
    open_for: Duration,
    answer_within: Duration,
    sessions: Mutex<HashMap<String, Session>>,
}

impl Default for StudioActionGate {
    fn default() -> Self {
        Self::with_timeouts(OPEN_FOR, ANSWER_WITHIN)
    }
}

impl StudioActionGate {
    pub fn with_timeouts(open_for: Duration, answer_within: Duration) -> Self {
        Self {
            open_for,
            answer_within,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The hosting page's heartbeat: marks the session open and hands over
    /// calls not yet delivered.
    pub fn poll(&self, conversation: &str) -> Vec<ActionCall> {
        let mut sessions = self.sessions();
        let session = sessions.entry(conversation.to_owned()).or_default();
        session.seen = Some(Instant::now());
        std::mem::take(&mut session.queued)
    }

    pub fn is_open(&self, conversation: &str) -> bool {
        self.sessions()
            .get(conversation)
            .and_then(|session| session.seen)
            .is_some_and(|seen| seen.elapsed() < self.open_for)
    }

    /// Runs `name` in the app open for `conversation` and returns its result.
    pub async fn call(&self, conversation: &str, name: &str, input: Value) -> Result<Value> {
        let id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut sessions = self.sessions();
            let session = sessions
                .get_mut(conversation)
                .filter(|session| session.seen.is_some_and(|s| s.elapsed() < self.open_for))
                .ok_or_else(|| {
                    AppError::Validation(format!(
                        "{UNAVAILABLE}: the Studio is not open, so its actions cannot run. Ask \
                         the operator to open it."
                    ))
                })?;
            session.queued.push(ActionCall {
                id: id.clone(),
                name: name.to_owned(),
                input,
            });
            session.waiting.insert(id.clone(), tx);
        }
        let outcome = tokio::time::timeout(self.answer_within, rx).await;
        let mut sessions = self.sessions();
        if let Some(session) = sessions.get_mut(conversation) {
            session.queued.retain(|call| call.id != id);
            session.waiting.remove(&id);
        }
        match outcome {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(message))) => Err(AppError::Validation(format!(
                "Studio action {name} failed: {message}"
            ))),
            Ok(Err(_)) | Err(_) => Err(AppError::Validation(format!(
                "{UNAVAILABLE}: the Studio did not answer action {name} in time"
            ))),
        }
    }

    /// The app's answer to call `id` of `conversation`.
    pub fn resolve(&self, conversation: &str, id: &str, outcome: Outcome) -> Result<()> {
        let waiter = self
            .sessions()
            .get_mut(conversation)
            .and_then(|session| session.waiting.remove(id))
            .ok_or_else(|| AppError::NotFound(format!("studio action call {id}")))?;
        let _ = waiter.send(outcome);
        Ok(())
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
