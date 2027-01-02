//! Short-circuits stuck ReAct loops that repeat the exact same failing tool call consecutively.
use std::sync::Mutex;

use rushdino_common::models::ToolCall;
use serde_json::Value;

use super::{GuardAction, ToolInterceptor};
use crate::react_loop::ToolOutput;

#[derive(Default)]
struct RepeatState {
    last_call: Option<(String, String)>,
    consecutive_errors: usize,
}

/// Blocks the `(limit + 1)`-th consecutive identical failing `(tool_name, arguments)` call and
/// resets immediately on any successful tool call or any different call/arguments.
pub struct LoopGuard {
    limit: usize,
    state: Mutex<RepeatState>,
}

impl LoopGuard {
    pub fn new(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            state: Mutex::new(RepeatState::default()),
        }
    }

    fn call_signature(call: &ToolCall) -> (String, String) {
        (call.name.clone(), canonical_json(&call.arguments))
    }
}

impl ToolInterceptor for LoopGuard {
    fn before(&self, call: &ToolCall) -> GuardAction {
        let sig = Self::call_signature(call);
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.last_call.as_ref() == Some(&sig) && guard.consecutive_errors >= self.limit {
            return GuardAction::Block(format!(
                "stopped repeating the same failing tool call '{}' ({} consecutive identical errors); \
                 try a different approach or explain the blocker to the user",
                call.name, guard.consecutive_errors
            ));
        }
        GuardAction::Continue
    }

    fn after(&self, call: &ToolCall, output: ToolOutput) -> ToolOutput {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !output.is_error {
            guard.last_call = None;
            guard.consecutive_errors = 0;
            return output;
        }
        let sig = Self::call_signature(call);
        if guard.last_call.as_ref() == Some(&sig) {
            guard.consecutive_errors = guard.consecutive_errors.saturating_add(1);
        } else {
            guard.last_call = Some(sig);
            guard.consecutive_errors = 1;
        }
        output
    }
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = String::from("{");
            for (idx, k) in keys.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                out.push_str(&canonical_json(&map[*k]));
            }
            out.push('}');
            out
        }
        Value::Array(items) => {
            let mut out = String::from("[");
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&canonical_json(item));
            }
            out.push(']');
            out
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}
