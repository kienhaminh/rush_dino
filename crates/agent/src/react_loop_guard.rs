use rushdino_common::models::ToolCall;

/// Refuses a tool call that repeats the same tool with the same arguments
/// `limit` times in a row; once it refuses one, the turn wraps up.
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

    pub(crate) fn tripped(&self) -> bool {
        self.tripped
    }
}
