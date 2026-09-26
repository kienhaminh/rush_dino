use std::sync::Arc;

use rushdino_common::{models::ToolCall, AppError, Result};

use crate::{react_loop::ToolTimingRecord, tracing::TraceContext};

/// Stops a turn that repeats the same tool call with the same arguments.
pub(crate) struct RepeatGuard {
    limit: usize,
    last: Option<(String, serde_json::Value)>,
    streak: usize,
}

impl RepeatGuard {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            last: None,
            streak: 0,
        }
    }

    pub(crate) fn check(
        &mut self,
        calls: &[ToolCall],
        timing: &[ToolTimingRecord],
        trace: Option<&Arc<TraceContext>>,
    ) -> Result<()> {
        if self.limit == 0 {
            return Ok(());
        }
        for call in calls {
            let signature = (call.name.clone(), call.arguments.clone());
            if self.last.as_ref() == Some(&signature) {
                self.streak += 1;
            } else {
                self.last = Some(signature);
                self.streak = 1;
            }
            if self.streak < self.limit {
                continue;
            }
            let span_id = timing
                .iter()
                .rev()
                .find(|record| record.tool_call_id == call.id)
                .and_then(|record| record.span_id.as_deref());
            if let (Some(trace), Some(span_id)) = (trace, span_id) {
                trace.note_loop_stall(span_id);
            }
            return Err(AppError::LoopStall(format!(
                "`{}` was called {} times in a row with the same arguments",
                call.name, self.streak
            )));
        }
        Ok(())
    }
}
