use std::collections::{HashMap, HashSet};

use rushdino_common::models::ToolCall;

use crate::tool_call_metrics::{next_step, shuts_out_for_turn};

/// Refuses a tool call that repeats the same tool with the same arguments
/// `limit` times in a row; once it refuses one, the turn wraps up.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct RepeatGuard {
    limit: usize,
    last: Option<(String, serde_json::Value)>,
    streak: usize,
    tripped: bool,
}

impl RepeatGuard {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            last: None,
            streak: 0,
            tripped: false,
        }
    }

    /// The refusal for `call`, if it completes a run of identical calls.
    pub(crate) fn refusal(&mut self, call: &ToolCall) -> Option<String> {
        if self.limit == 0 {
            return None;
        }
        let signature = (call.name.clone(), call.arguments.clone());
        if self.last.as_ref() == Some(&signature) {
            self.streak += 1;
        } else {
            self.last = Some(signature);
            self.streak = 1;
        }
        if self.streak < self.limit {
            return None;
        }
        self.tripped = true;
        Some(format!(
            "loop detected: `{}` was called {} times in a row with the same arguments, \
             so this call was not run",
            call.name, self.streak
        ))
    }
}

/// A tool call the turn refuses before running it.
pub(crate) struct Refusal {
    pub kind: &'static str,
    pub message: String,
}

/// What one turn refuses before a tool call runs: repeated calls, calls past a
/// tool's per-turn cap, and tools a service shut out earlier in the turn.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct TurnGuard {
    repeats: RepeatGuard,
    call_counts: HashMap<String, usize>,
    shut_out: HashMap<String, String>,
    capped: HashSet<String>,
}

impl TurnGuard {
    pub(crate) fn new(repeat_limit: usize) -> Self {
        Self {
            repeats: RepeatGuard::new(repeat_limit),
            call_counts: HashMap::new(),
            shut_out: HashMap::new(),
            capped: HashSet::new(),
        }
    }

    /// Why `call` must not run, or `None` after counting it against `max_per_turn`.
    pub(crate) fn refusal(
        &mut self,
        call: &ToolCall,
        max_per_turn: Option<usize>,
    ) -> Option<Refusal> {
        if let Some(message) = self.repeats.refusal(call) {
            return Some(Refusal {
                kind: "loop_stall",
                message,
            });
        }
        if let Some(kind) = self.shut_out.get(&call.name) {
            let mut message = format!(
                "`{}` is unavailable for the rest of this turn: it failed with {kind}.",
                call.name
            );
            if let Some(step) = next_step(kind) {
                message = format!("{message}\nNext: {step}");
            }
            return Some(Refusal {
                kind: "turn_blocked",
                message,
            });
        }
        let count = self.call_counts.entry(call.name.clone()).or_insert(0);
        if let Some(max) = max_per_turn.filter(|max| *count >= *max) {
            return Some(Refusal {
                kind: "turn_limit",
                message: format!(
                    "Rate limit: {name} has been called {count} time(s) this turn (max {max}). \
                     Batch every query into one call next time, and use web_fetch to read \
                     specific URLs from previous results instead of searching again.",
                    name = call.name,
                ),
            });
        }
        *count += 1;
        if max_per_turn.is_some_and(|max| *count >= max) {
            self.capped.insert(call.name.clone());
        }
        None
    }

    /// Whether the turn still offers `tool` to the model.
    pub(crate) fn offers(&self, tool: &str) -> bool {
        !self.capped.contains(tool) && !self.shut_out.contains_key(tool)
    }

    /// Shuts `tool` out for the rest of the turn when `kind` will not clear within it.
    pub(crate) fn record_failure(&mut self, tool: &str, kind: &str) {
        if shuts_out_for_turn(kind) {
            self.shut_out.insert(tool.to_owned(), kind.to_owned());
        }
    }

    /// A repeated call was refused, so the turn should wrap up.
    pub(crate) fn stalled(&self) -> bool {
        self.repeats.tripped
    }
}
