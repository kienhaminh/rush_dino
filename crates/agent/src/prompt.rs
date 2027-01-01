//! Minimal system prompt assembly shared across all bots.
use rushdino_common::models::{Message, Role};
use uuid::Uuid;

/// Shared system rules compiled from `crates/agent/src/prompts/system.md`.
pub const SYSTEM_PROMPT: &str = include_str!("prompts/system.md");

/// Per-bot identity fields prepended ahead of the shared [`SYSTEM_PROMPT`].
#[derive(Debug, Clone, Copy)]
pub struct BotIdentity<'a> {
    pub name: &'a str,
    pub instructions: Option<&'a str>,
    pub tone: Option<&'a str>,
}

impl BotIdentity<'_> {
    /// Renders `# Identity`, optional `## Instructions` / `## Tone`, and the shared [`SYSTEM_PROMPT`].
    pub fn system_prompt(&self) -> String {
        let name = match self.name.trim() {
            "" => "Assistant",
            trimmed => trimmed,
        };
        let mut out = format!("# Identity\n\nYou are {name}.");

        if let Some(instructions) = self.instructions.map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str("\n\n## Instructions\n\n");
            out.push_str(instructions);
        }

        if let Some(tone) = self.tone.map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str("\n\n## Tone\n\n");
            out.push_str(tone);
        }

        out.push_str("\n\n");
        out.push_str(SYSTEM_PROMPT.trim());
        out
    }

    /// Builds the cache-pinned `Role::System` message for a turn.
    pub fn system_message(&self) -> Message {
        let mut msg = Message::new(
            Uuid::new_v4().to_string(),
            Role::System,
            self.system_prompt(),
        );
        msg.cache_breakpoint = Some(true);
        msg
    }
}
