use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use serde::Serialize;
use tokio::sync::{broadcast, Notify};

const CHANNEL_CAPACITY: usize = 512;

/// Ephemeral token/thinking delta broadcast for a single conversation run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStreamDelta {
    #[serde(skip_serializing)]
    pub conversation_id: String,
    pub run_id: String,
    pub text_delta: String,
    pub thinking_delta: String,
    pub reset: bool,
}

#[derive(Debug)]
struct ConversationStreamState {
    sender: broadcast::Sender<LiveStreamDelta>,
    run_id: Option<String>,
    text: String,
    thinking: String,
}

impl ConversationStreamState {
    fn new() -> Self {
        let (sender, _) = broadcast::channel(CHANNEL_CAPACITY);
        Self {
            sender,
            run_id: None,
            text: String::new(),
            thinking: String::new(),
        }
    }

    fn clear_draft(&mut self) {
        self.run_id = None;
        self.text.clear();
        self.thinking.clear();
    }

    fn is_idle(&self) -> bool {
        self.run_id.is_none() && self.sender.receiver_count() == 0
    }
}

/// In-memory ephemeral live-draft bus keyed by `conversation_id` (zero SQLite writes).
#[derive(Debug, Default)]
pub struct LiveStreamBus {
    channels: Mutex<HashMap<String, ConversationStreamState>>,
    writing_started: Arc<Notify>,
}

impl LiveStreamBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn writing_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.writing_started)
    }

    pub fn is_writing_text(&self, conversation_id: &str) -> bool {
        let channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        channels
            .get(conversation_id)
            .is_some_and(|state| state.run_id.is_some() && !state.text.is_empty())
    }

    pub fn has_writing_text(&self) -> bool {
        let channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        channels
            .values()
            .any(|state| state.run_id.is_some() && !state.text.is_empty())
    }

    pub fn publish_text(&self, conversation_id: &str, run_id: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        let started_writing = {
            let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
            let state = channels
                .entry(conversation_id.to_owned())
                .or_insert_with(ConversationStreamState::new);
            if state.run_id.as_deref() != Some(run_id) {
                state.clear_draft();
                state.run_id = Some(run_id.to_owned());
            }
            let was_empty = state.text.is_empty();
            state.text.push_str(text);
            let _ = state.sender.send(LiveStreamDelta {
                conversation_id: conversation_id.to_owned(),
                run_id: run_id.to_owned(),
                text_delta: text.to_owned(),
                thinking_delta: String::new(),
                reset: false,
            });
            was_empty
        };
        if started_writing {
            self.writing_started.notify_waiters();
        }
    }

    pub fn publish_thinking(&self, conversation_id: &str, run_id: &str, thinking: &str) {
        if thinking.is_empty() {
            return;
        }
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        let state = channels
            .entry(conversation_id.to_owned())
            .or_insert_with(ConversationStreamState::new);
        if state.run_id.as_deref() != Some(run_id) {
            state.clear_draft();
            state.run_id = Some(run_id.to_owned());
        }
        state.thinking.push_str(thinking);
        let _ = state.sender.send(LiveStreamDelta {
            conversation_id: conversation_id.to_owned(),
            run_id: run_id.to_owned(),
            text_delta: String::new(),
            thinking_delta: thinking.to_owned(),
            reset: false,
        });
    }

    /// Clears any accumulated draft for `(conversation_id, run_id)` and notifies subscribers.
    pub fn reset(&self, conversation_id: &str, run_id: &str) {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        let Some(state) = channels.get_mut(conversation_id) else {
            return;
        };
        let had_content = state.run_id.as_deref() == Some(run_id)
            && (!state.text.is_empty() || !state.thinking.is_empty());
        if state.run_id.as_deref() == Some(run_id) {
            state.clear_draft();
        }
        if had_content {
            let _ = state.sender.send(LiveStreamDelta {
                conversation_id: conversation_id.to_owned(),
                run_id: run_id.to_owned(),
                text_delta: String::new(),
                thinking_delta: String::new(),
                reset: true,
            });
        }
        if state.is_idle() {
            channels.remove(conversation_id);
        }
    }

    /// Clears any draft for `conversation_id` regardless of run ID (e.g. session reset).
    pub fn reset_conversation(&self, conversation_id: &str) {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        let Some(state) = channels.get_mut(conversation_id) else {
            return;
        };
        if let Some(run_id) = state.run_id.take() {
            state.text.clear();
            state.thinking.clear();
            let _ = state.sender.send(LiveStreamDelta {
                conversation_id: conversation_id.to_owned(),
                run_id,
                text_delta: String::new(),
                thinking_delta: String::new(),
                reset: true,
            });
        }
        if state.is_idle() {
            channels.remove(conversation_id);
        }
    }

    /// Drops the stored server snapshot after the durable message has committed.
    /// Does not emit a `reset` frame so clients transition directly to the durable message.
    pub fn clear_completed(&self, conversation_id: &str, run_id: &str) {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        let Some(state) = channels.get_mut(conversation_id) else {
            return;
        };
        if state.run_id.as_deref() == Some(run_id) {
            state.clear_draft();
        }
        if state.is_idle() {
            channels.remove(conversation_id);
        }
    }

    /// Subscribes to future deltas and returns any currently active draft as an idempotent reset frame.
    pub fn subscribe(
        &self,
        conversation_id: &str,
    ) -> (
        broadcast::Receiver<LiveStreamDelta>,
        Option<LiveStreamDelta>,
    ) {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        let state = channels
            .entry(conversation_id.to_owned())
            .or_insert_with(ConversationStreamState::new);
        let rx = state.sender.subscribe();
        let initial = state.run_id.as_ref().and_then(|run_id| {
            if state.text.is_empty() && state.thinking.is_empty() {
                None
            } else {
                Some(LiveStreamDelta {
                    conversation_id: conversation_id.to_owned(),
                    run_id: run_id.clone(),
                    text_delta: state.text.clone(),
                    thinking_delta: state.thinking.clone(),
                    reset: true,
                })
            }
        });
        (rx, initial)
    }

    /// Returns a full reset snapshot for a lagged subscriber if a draft is still active.
    pub fn snapshot(&self, conversation_id: &str) -> Option<LiveStreamDelta> {
        let channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        let state = channels.get(conversation_id)?;
        let run_id = state.run_id.as_ref()?;
        Some(LiveStreamDelta {
            conversation_id: conversation_id.to_owned(),
            run_id: run_id.clone(),
            text_delta: state.text.clone(),
            thinking_delta: state.thinking.clone(),
            reset: true,
        })
    }

    pub fn prune_if_unused(&self, conversation_id: &str) {
        let mut channels = self.channels.lock().unwrap_or_else(|e| e.into_inner());
        if channels
            .get(conversation_id)
            .is_some_and(ConversationStreamState::is_idle)
        {
            channels.remove(conversation_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_accumulates_resets_and_clears_without_leaking_entries() {
        let bus = LiveStreamBus::new();
        let (mut rx, initial) = bus.subscribe("c1");
        assert!(initial.is_none());

        bus.publish_thinking("c1", "r1", "plan");
        bus.publish_text("c1", "r1", "hello");
        bus.publish_text("c1", "r1", " world");

        let d1 = rx.try_recv().unwrap();
        assert_eq!(d1.thinking_delta, "plan");
        assert!(!d1.reset);
        let d2 = rx.try_recv().unwrap();
        assert_eq!(d2.text_delta, "hello");
        let d3 = rx.try_recv().unwrap();
        assert_eq!(d3.text_delta, " world");

        // Late subscriber receives full accumulated state as a reset frame.
        let (_rx2, late_initial) = bus.subscribe("c1");
        let snap = late_initial.expect("active draft snapshot");
        assert_eq!(snap.run_id, "r1");
        assert_eq!(snap.text_delta, "hello world");
        assert_eq!(snap.thinking_delta, "plan");
        assert!(snap.reset);

        // Reset clears snapshot and emits reset=true.
        bus.reset("c1", "r1");
        let reset_ev = rx.try_recv().unwrap();
        assert!(reset_ev.reset);
        assert!(reset_ev.text_delta.is_empty());
        assert!(bus.snapshot("c1").is_none());

        // Clear completed cleans up map once subscribers drop.
        bus.publish_text("c1", "r2", "final");
        bus.clear_completed("c1", "r2");
        assert!(bus.snapshot("c1").is_none());
        drop(rx);
        drop(_rx2);
        bus.prune_if_unused("c1");
        assert!(bus.channels.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn writing_text_state_ignores_thinking_and_clears_on_reset_and_completion() {
        let bus = LiveStreamBus::new();
        let notify = bus.writing_notify();
        assert!(!bus.has_writing_text());
        assert!(!bus.is_writing_text("c1"));

        bus.publish_thinking("c1", "r1", "searching");
        assert!(!bus.has_writing_text());
        assert!(!bus.is_writing_text("c1"));

        let notified = notify.notified();
        tokio::pin!(notified);
        bus.publish_text("c1", "r1", "Hello");
        assert!(bus.has_writing_text());
        assert!(bus.is_writing_text("c1"));
        tokio::time::timeout(std::time::Duration::from_millis(100), notified)
            .await
            .expect("writing_notify fires when text starts");

        bus.reset("c1", "r1");
        assert!(!bus.has_writing_text());
        assert!(!bus.is_writing_text("c1"));

        bus.publish_text("c1", "r1", "Final");
        assert!(bus.is_writing_text("c1"));
        bus.clear_completed("c1", "r1");
        assert!(!bus.has_writing_text());
        assert!(!bus.is_writing_text("c1"));
    }
}
