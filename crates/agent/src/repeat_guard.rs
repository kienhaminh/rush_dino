use std::{collections::HashMap, sync::Arc};

use rushdino_common::{models::ToolCall, AppError};

use crate::tracing::TraceContext;

/// Stops a turn that calls the same tool with the same arguments too many times in a row.
pub(crate) struct RepeatGuard {
    threshold: usize,
    last: Option<(String, String)>,
    streak: usize,
}

/// What one round of tool calls left behind for the guard.
pub(crate) struct RoundOutcome {
    pub span_ids: HashMap<String, String>,
    pub nested_stall: Option<String>,
}

impl RepeatGuard {
    /// A threshold of 0 disables the guard.
    pub(crate) fn new(threshold: usize) -> Self {
        Self {
            threshold,
            last: None,
            streak: 0,
        }
    }

    /// Returns the call that completes a run of `threshold` identical calls.
    pub(crate) fn observe(&mut self, calls: &[ToolCall]) -> Option<ToolCall> {
        let mut hit = None;
        for call in calls {
            let key = (
                call.name.clone(),
                serde_json::to_string(&call.arguments).unwrap_or_default(),
            );
            if self.last.as_ref() == Some(&key) {
                self.streak += 1;
            } else {
                self.last = Some(key);
                self.streak = 1;
            }
            if self.threshold > 0 && self.streak >= self.threshold && hit.is_none() {
                hit = Some(call.clone());
            }
        }
        hit
    }

    /// The error that stops the turn, with the span that caused it noted on `trace`.
    pub(crate) fn stall(
        &self,
        hit: Option<&ToolCall>,
        round: &RoundOutcome,
        trace: Option<&Arc<TraceContext>>,
    ) -> Option<AppError> {
        if let Some(message) = &round.nested_stall {
            return Some(AppError::LoopStall(message.clone()));
        }
        let call = hit?;
        if let (Some(trace), Some(span_id)) = (trace, round.span_ids.get(&call.id)) {
            trace.note_loop_stall(span_id);
        }
        Some(AppError::LoopStall(format!(
            "{} was called {} times in a row with identical arguments",
            call.name, self.threshold
        )))
    }
}
