use std::collections::{BTreeSet, HashMap};

use rushdino_common::models::ToolCall;

use crate::tool_call_metrics::{next_step, shuts_out_for_turn};

/// Refuses a tool call that repeats the same tool with the same arguments
/// `limit` times in a row, or alternates the same two calls `limit` pairs in a row.
/// The first refusal at `limit` returns a tool error so the agent can pivot or
/// call `send_user`; repeating again past the refusal trips the hard stall.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct RepeatGuard {
    limit: usize,
    last: Option<(String, serde_json::Value)>,
    streak: usize,
    #[serde(default)]
    recent: Vec<(String, serde_json::Value)>,
    #[serde(default)]
    recent_polls: Vec<bool>,
    #[serde(default)]
    refused_last: bool,
    tripped: bool,
}

/// Allow legitimate polling of status-check tools while desktop jobs/renders
/// execute, without letting runaway loops spin indefinitely.
const STATUS_POLL_REPEAT_LIMIT: usize = 60;

impl RepeatGuard {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            last: None,
            streak: 0,
            recent: Vec::new(),
            recent_polls: Vec::new(),
            refused_last: false,
            tripped: false,
        }
    }

    /// The refusal for `call`, if it completes a run of identical or alternating calls.
    pub(crate) fn refusal(&mut self, call: &ToolCall, is_status_poll: bool) -> Option<String> {
        if self.limit == 0 {
            return None;
        }
        let effective_limit = if is_status_poll {
            self.limit.max(STATUS_POLL_REPEAT_LIMIT)
        } else {
            self.limit
        };
        let signature = (call.name.clone(), call.arguments.clone());
        if self.last.as_ref() == Some(&signature) {
            self.streak += 1;
        } else {
            self.last = Some(signature.clone());
            self.streak = 1;
        }
        let window = self.limit.saturating_mul(2);
        if window > 0 && self.recent.len() >= window {
            let drain = self.recent.len() - window + 1;
            self.recent.drain(..drain);
            if self.recent_polls.len() >= drain {
                self.recent_polls.drain(..drain);
            } else {
                self.recent_polls.clear();
            }
        }
        self.recent.push(signature);
        self.recent_polls.push(is_status_poll);

        if self.streak >= effective_limit {
            if self.refused_last || self.streak > effective_limit {
                self.tripped = true;
            }
            self.refused_last = true;
            return Some(format!(
                "loop detected: `{}` was called {} times in a row with the same arguments, \
                 so this call was not run",
                call.name, self.streak
            ));
        }

        if self.limit >= 2 && self.recent.len() == window {
            let first = &self.recent[0];
            let second = &self.recent[1];
            let involves_poll = self.recent_polls.first().copied().unwrap_or(false)
                || self.recent_polls.get(1).copied().unwrap_or(false);
            let alternating = !involves_poll
                && first != second
                && self.recent.iter().enumerate().all(|(idx, item)| {
                    if idx % 2 == 0 {
                        item == first
                    } else {
                        item == second
                    }
                });
            if alternating {
                if self.refused_last {
                    self.tripped = true;
                }
                self.refused_last = true;
                return Some(format!(
                    "loop detected: `{}` and `{}` alternated {} times in a row with the same arguments, \
                     so this call was not run",
                    first.0, second.0, self.limit
                ));
            }
        }
        self.refused_last = false;
        None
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
    /// Unsourced items a send to other people was already held for once (`tool` NUL `item`).
    #[serde(default)]
    held: BTreeSet<String>,
}

impl TurnGuard {
    pub(crate) fn new(repeat_limit: usize) -> Self {
        Self {
            repeats: RepeatGuard::new(repeat_limit),
            call_counts: HashMap::new(),
            shut_out: HashMap::new(),
            held: BTreeSet::new(),
        }
    }

    /// Why `call` must not run, or `None` after counting it against `max_per_turn`.
    pub(crate) fn refusal(
        &mut self,
        call: &ToolCall,
        max_per_turn: Option<usize>,
        is_status_poll: bool,
    ) -> Option<Refusal> {
        if let Some(message) = self.repeats.refusal(call, is_status_poll) {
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
            let hint = if call.name == "web_search" {
                " Batch every query into one call next time, and use web_fetch to read specific URLs from previous results instead of searching again."
            } else {
                ""
            };
            return Some(Refusal {
                kind: "turn_limit",
                message: format!(
                    "Rate limit: {name} has been called {count} time(s) this turn (max {max}).{hint}",
                    name = call.name,
                ),
            });
        }
        *count += 1;
        None
    }

    /// Holds a send to other people once for `unsupported` items (see
    /// [`crate::safety::grounding`]): the first time an item comes up the call is refused and the
    /// bot is told; the same item sent again by the same tool goes through.
    pub(crate) fn hold_unsupported(
        &mut self,
        tool: &str,
        unsupported: &[String],
    ) -> Option<Refusal> {
        let new: Vec<String> = unsupported
            .iter()
            .filter(|item| !self.held.contains(&format!("{tool}\0{item}")))
            .cloned()
            .collect();
        if new.is_empty() {
            return None;
        }
        for item in &new {
            self.held.insert(format!("{tool}\0{item}"));
        }
        Some(Refusal {
            kind: "unsourced",
            message: crate::safety::grounding::hold_message(&new),
        })
    }

    /// Holds a `send_user` / `render_ui` call once for broken or blocked file links (see
    /// [`crate::safety::link_check`]): sending the exact same link again lets it through.
    pub(crate) fn hold_broken_links(
        &mut self,
        tool: &str,
        broken: &[crate::safety::link_check::BrokenLink],
    ) -> Option<Refusal> {
        let new: Vec<crate::safety::link_check::BrokenLink> = broken
            .iter()
            .filter(|item| !self.held.contains(&format!("link\0{tool}\0{}", item.href)))
            .cloned()
            .collect();
        if new.is_empty() {
            return None;
        }
        for item in &new {
            self.held.insert(format!("link\0{tool}\0{}", item.href));
        }
        Some(Refusal {
            kind: "broken_link",
            message: crate::safety::link_check::hold_message(&new),
        })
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

#[cfg(test)]
#[path = "react_loop_guard_tests.rs"]
mod tests;

#[cfg(test)]
mod status_poll_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_poll_does_not_stall_prematurely_but_stays_bounded() {
        let mut guard = TurnGuard::new(3);
        let poll = ToolCall {
            id: "poll".to_owned(),
            name: "custom_poller".to_owned(),
            arguments: json!({"operation_id": "op-1"}),
        };
        for attempt in 1..STATUS_POLL_REPEAT_LIMIT {
            assert!(
                guard.refusal(&poll, None, true).is_none(),
                "legitimate poll #{attempt} should not be refused"
            );
            assert!(!guard.stalled());
        }
        let soft = guard
            .refusal(&poll, None, true)
            .expect("poll at bounded ceiling should soft-refuse");
        assert_eq!(soft.kind, "loop_stall");
        assert!(!guard.stalled());
        assert!(guard.refusal(&poll, None, true).is_some());
        assert!(guard.stalled());
    }
}
