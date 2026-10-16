//! Provider-neutral observations. They never grant authority or create scheduler edges.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::tracing::{ModelIdentity, SpanKind, SpanStart, TraceContext};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CodingAgentEventKind {
    ToolStarted,
    ToolFinished,
    SubagentStarted,
    SubagentFinished,
    WorkItem,
    #[default]
    Coverage,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CodingAgentEvent {
    pub kind: CodingAgentEventKind,
    pub session_id: Option<String>,
    pub tool_call_id: Option<String>,
    pub parent_tool_call_id: Option<String>,
    pub name: Option<String>,
    pub is_error: Option<bool>,
    pub detail: Option<String>,
    pub source_id: Option<String>,
}

pub trait CodingAgentEventSink: Send + Sync {
    fn record(&self, event: CodingAgentEvent);
}

struct Call {
    id: String,
    parent_span_id: Option<String>,
    span: Option<Arc<TraceContext>>,
    finished: bool,
    pending_result: Option<CodingAgentEvent>,
}

#[derive(Default)]
struct State {
    calls: HashMap<(Option<String>, String), Call>,
    seen: HashSet<String>,
    sequence: u64,
    closed: bool,
}

/// Binds untrusted provider IDs to a trusted local run and the existing trace store.
/// The trace queue's normal retention and loss semantics apply to these observations.
pub struct CodingAgentTrace {
    root: Arc<TraceContext>,
    provider: String,
    epoch: String,
    initial_drops: u64,
    state: Mutex<State>,
}

const MAX_EVENTS: u64 = 16_384;
const MAX_CALLS: usize = 4096;

impl CodingAgentTrace {
    pub fn new(root: Arc<TraceContext>, provider: &str) -> Arc<Self> {
        Arc::new(Self {
            initial_drops: root
                .store
                .dropped_spans
                .load(std::sync::atomic::Ordering::Relaxed),
            root,
            provider: provider.to_owned(),
            epoch: Uuid::new_v4().to_string(),
            state: Mutex::default(),
        })
    }

    fn partial(&self) {
        self.root
            .set_attribute("codingAgentCoverage", json!("partial"));
    }

    fn call_id(state: &mut State, session: &Option<String>, id: &str) -> Option<String> {
        if state.calls.len() >= MAX_CALLS
            && !state.calls.contains_key(&(session.clone(), id.to_owned()))
        {
            return None;
        }
        Some(
            state
                .calls
                .entry((session.clone(), id.to_owned()))
                .or_insert_with(|| Call {
                    id: Uuid::new_v4().to_string(),
                    parent_span_id: None,
                    span: None,
                    finished: false,
                    pending_result: None,
                })
                .id
                .clone(),
        )
    }

    fn parent(&self, span_id: String) -> Arc<TraceContext> {
        TraceContext::attach(
            self.root.store.clone(),
            self.root.trace_id.clone(),
            span_id,
            SpanKind::ToolCall,
            ModelIdentity::default(),
            self.root.attribution.clone(),
        )
    }

    fn finish_call(&self, call: &mut Call, event: &CodingAgentEvent) {
        if call.finished {
            return;
        }
        let Some(span) = &call.span else {
            call.pending_result = Some(event.clone());
            return;
        };
        if event.is_error == Some(false) {
            span.finish_ok(event.detail.as_deref());
        } else {
            if event.is_error.is_none() {
                self.partial();
            }
            span.finish_error(event.detail.as_deref());
        }
        call.finished = true;
    }

    /// Missing results remain unknown, even when the enclosing agent reports success.
    pub fn close(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.closed {
            return;
        }
        state.closed = true;
        for call in state.calls.values_mut() {
            if call.span.is_none() {
                self.partial();
                let parent = call
                    .parent_span_id
                    .clone()
                    .map(|id| self.parent(id))
                    .unwrap_or_else(|| self.root.clone());
                call.span = Some(parent.child(SpanStart {
                    span_id: Some(call.id.clone()),
                    attributes: Some(json!({"coverage":"partial", "missingStart":true})),
                    ..SpanStart::new(SpanKind::ToolCall, "Unobserved external tool")
                }));
            }
            if let Some(result) = call.pending_result.take() {
                self.finish_call(call, &result);
            }
            if !call.finished {
                self.partial();
                if let Some(span) = &call.span {
                    span.set_attribute("outcome", json!("unknown"));
                    span.finish_error(Some("External tool result was not observed"));
                }
                call.finished = true;
            }
        }
        if self
            .root
            .store
            .dropped_spans
            .load(std::sync::atomic::Ordering::Relaxed)
            > self.initial_drops
        {
            self.partial();
        }
        self.root
            .set_attribute("codingAgentEventCount", json!(state.sequence));
    }
}

impl CodingAgentEventSink for CodingAgentTrace {
    fn record(&self, mut event: CodingAgentEvent) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.closed {
            return;
        }
        if state.sequence >= MAX_EVENTS {
            self.partial();
            if matches!(
                event.kind,
                CodingAgentEventKind::ToolFinished | CodingAgentEventKind::SubagentFinished
            ) {
                if let Some(id) = &event.tool_call_id {
                    if let Some(call) = state.calls.get_mut(&(event.session_id.clone(), id.clone()))
                    {
                        self.finish_call(call, &event);
                    }
                }
            }
            return;
        }
        // Bound metadata before retaining it. Payload excerpts use TraceStore redaction.
        for value in [
            &mut event.session_id,
            &mut event.tool_call_id,
            &mut event.parent_tool_call_id,
            &mut event.name,
            &mut event.source_id,
        ]
        .into_iter()
        .flatten()
        {
            if value.len() > 512 {
                self.partial();
                return;
            }
            *value = self.root.store.redact(value);
        }
        if let Some(id) = &event.source_id {
            let key = format!("{:?}:{:?}:{}", event.session_id, event.kind, id);
            if !state.seen.insert(key) {
                return;
            }
        }
        state.sequence += 1;
        let event_id = format!("{}:{}", self.epoch, state.sequence);
        self.root.record_control("coding_agent.event", "External agent observation", json!({
            "schemaVersion":1, "eventId":event_id, "sequence":state.sequence,
            "provider":self.provider, "kind":event.kind, "sessionId":event.session_id,
            "toolCallId":event.tool_call_id, "parentToolCallId":event.parent_tool_call_id,
            "sourceId":event.source_id, "name":event.name, "isError":event.is_error,
            "detail": event.detail.as_deref().map(|s| self.root.store.redact_with_limit(s, 2048).0),
            "runSpanId":self.root.span_id,
        }));
        use CodingAgentEventKind::*;
        if event.kind == Coverage {
            self.partial();
            return;
        }
        if event.kind == WorkItem {
            return;
        }
        let Some(id) = &event.tool_call_id else {
            self.partial();
            return;
        };
        let Some(span_id) = Self::call_id(&mut state, &event.session_id, id) else {
            self.partial();
            return;
        };
        let parent_span_id = match &event.parent_tool_call_id {
            Some(parent_id) if parent_id != id => {
                let parent = Self::call_id(&mut state, &event.session_id, parent_id);
                if parent.is_none() {
                    self.partial();
                }
                parent
            }
            Some(_) => {
                self.partial();
                None
            }
            None => None,
        };
        let call = state
            .calls
            .get_mut(&(event.session_id.clone(), id.clone()))
            .unwrap();
        if call.parent_span_id.is_none() {
            call.parent_span_id = parent_span_id;
        }
        if matches!(event.kind, ToolStarted | SubagentStarted) {
            let parent = call
                .parent_span_id
                .clone()
                .map(|id| self.parent(id))
                .unwrap_or_else(|| self.root.clone());
            if call.span.is_some() {
                return;
            }
            call.span = Some(parent.child(SpanStart {
                span_id: Some(span_id), input_excerpt: event.detail.as_deref(),
                attributes: Some(json!({"provider":self.provider,"externalSessionId":event.session_id,"externalToolCallId":id,"parentToolCallId":event.parent_tool_call_id})),
                ..SpanStart::new(SpanKind::ToolCall, event.name.as_deref().unwrap_or("External tool"))
            }));
            if let Some(result) = call.pending_result.take() {
                self.finish_call(call, &result);
            }
        } else {
            self.finish_call(call, &event);
        }
    }
}

impl Drop for CodingAgentTrace {
    fn drop(&mut self) {
        let closed = self.state.get_mut().map(|s| s.closed).unwrap_or(true);
        if !closed {
            self.close();
            self.root
                .finish_error(Some("Coding agent observation interrupted"));
        }
    }
}

#[cfg(test)]
#[path = "coding_events_tests.rs"]
mod tests;
