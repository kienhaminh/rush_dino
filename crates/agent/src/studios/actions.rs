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
/// The host shared by pages loaded before host ids existed. It is never
/// remembered as closed.
pub const LEGACY_HOST: &str = "legacy-page";
/// A page that has not polled for this long no longer hosts the session.
const OPEN_FOR: Duration = Duration::from_secs(75);
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// What the app answered for one call.
pub type Outcome = std::result::Result<Value, String>;

enum Answer {
    App(Outcome),
    /// The page that held the call closed before the app answered.
    Closed,
}

struct Waiter {
    /// The page that claimed the call, once one has.
    host: Option<String>,
    answer: oneshot::Sender<Answer>,
}

/// One Studio session's calls. Several pages may host the same session (two
/// tabs on the same Studio and Project); each polls with its own host id.
#[derive(Default)]
struct Session {
    hosts: HashMap<String, Instant>,
    queued: Vec<ActionCall>,
    waiting: HashMap<String, Waiter>,
}

/// Whether `at` lies within the last `open_for`.
fn recent(at: &Instant, open_for: Duration) -> bool {
    at.elapsed() < open_for
}

impl Session {
    fn is_open(&self, open_for: Duration) -> bool {
        self.hosts.values().any(|seen| recent(seen, open_for))
    }
}

pub struct StudioActionGate {
    open_for: Duration,
    answer_within: Duration,
    sessions: Mutex<HashMap<String, Session>>,
    /// Hosts that said they closed, by conversation and host, so a poll
    /// already in flight cannot reopen them. Locked after `sessions`.
    closed: Mutex<HashMap<(String, String), Instant>>,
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
            closed: Mutex::new(HashMap::new()),
        }
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn closed(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Instant>> {
        self.closed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Page `host`'s heartbeat: marks the session open and hands it the calls
    /// no page has claimed yet. A host that closed stays closed.
    pub fn poll(&self, conversation: &str, host: &str) -> Vec<ActionCall> {
        let mut sessions = self.sessions();
        let key = (conversation.to_owned(), host.to_owned());
        if self
            .closed()
            .get(&key)
            .is_some_and(|at| recent(at, self.open_for))
        {
            return Vec::new();
        }
        let session = sessions.entry(conversation.to_owned()).or_default();
        let open_for = self.open_for;
        session.hosts.retain(|_, seen| recent(seen, open_for));
        session.hosts.insert(host.to_owned(), Instant::now());
        let claimed = std::mem::take(&mut session.queued);
        for call in &claimed {
            if let Some(waiter) = session.waiting.get_mut(&call.id) {
                waiter.host = Some(host.to_owned());
            }
        }
        claimed
    }

    pub fn is_open(&self, conversation: &str) -> bool {
        self.sessions()
            .get(conversation)
            .is_some_and(|session| session.is_open(self.open_for))
    }

    /// Page `host` closed: the calls it claimed fail at once, and so do
    /// unclaimed ones when no other page still hosts the session.
    pub fn close(&self, conversation: &str, host: &str) {
        let mut sessions = self.sessions();
        if host != LEGACY_HOST {
            let mut closed = self.closed();
            let open_for = self.open_for;
            closed.retain(|_, at| recent(at, open_for));
            closed.insert((conversation.to_owned(), host.to_owned()), Instant::now());
        }
        let Some(session) = sessions.get_mut(conversation) else {
            return;
        };
        session.hosts.remove(host);
        let open = session.is_open(self.open_for);
        if !open {
            session.queued.clear();
        }
        let failed: Vec<String> = session
            .waiting
            .iter()
            .filter(|(_, waiter)| match &waiter.host {
                Some(claimer) => claimer == host,
                None => !open,
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in failed {
            if let Some(waiter) = session.waiting.remove(&id) {
                let _ = waiter.answer.send(Answer::Closed);
            }
        }
        if session.hosts.is_empty() && session.waiting.is_empty() {
            sessions.remove(conversation);
        }
    }

    /// Runs `name` in the app open for `conversation` and returns its result.
    pub async fn call(&self, conversation: &str, name: &str, input: Value) -> Result<Value> {
        let id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut sessions = self.sessions();
            let session = sessions
                .get_mut(conversation)
                .filter(|session| session.is_open(self.open_for))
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
            session.waiting.insert(
                id.clone(),
                Waiter {
                    host: None,
                    answer: tx,
                },
            );
        }
        // Forgets the call however this future ends, including a cancelled Run.
        let _forget = Forget {
            gate: self,
            conversation,
            id: &id,
        };
        match tokio::time::timeout(self.answer_within, rx).await {
            Ok(Ok(Answer::App(Ok(value)))) => Ok(value),
            Ok(Ok(Answer::App(Err(message)))) => Err(AppError::Validation(format!(
                "Studio action {name} failed: {message}"
            ))),
            Ok(Ok(Answer::Closed)) => Err(AppError::Validation(format!(
                "{UNAVAILABLE}: the Studio was closed before it answered action {name}"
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
        let _ = waiter.answer.send(Answer::App(outcome));
        Ok(())
    }
}

struct Forget<'a> {
    gate: &'a StudioActionGate,
    conversation: &'a str,
    id: &'a str,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        if let Some(session) = self.gate.sessions().get_mut(self.conversation) {
            session.queued.retain(|call| call.id != self.id);
            session.waiting.remove(self.id);
        }
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
