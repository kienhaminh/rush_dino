//! Operator team operations: persist teammates, assign work, and hand off tasks.
//!
//! These functions are the shipped persist / assign / handoff path used by the
//! HTTP API, CLI, and desktop HQ. They do not call an LLM.

mod assign;
mod teammates;
mod validation;

pub use assign::assign_work;
pub use teammates::{create_agent, list_teammates, persist_teammate, persist_teammate_async};
pub use validation::{
    assign_temperament, default_temperament, normalize_agent_name, teammate_is_data_capable,
    validate_capabilities, validate_effort, validate_model_tier, validate_oversight,
    validate_temperament, DEFAULT_TEMPERAMENTS,
};

#[cfg(test)]
use crate::{
    agent_manager::{AgentManager, OversightLevel},
    agent_message_store::AgentMessageStore,
    conversation::ConversationManager,
};
use crate::agent_manager::BotAvatarSpec;

/// Inbox sender identity for work assigned by the human operator.
pub const OPERATOR_ID: &str = "operator";

/// Tools every new teammate gets: the shell for the `rushdino` CLI (its inbox included) and
/// `read`.
pub const DEFAULT_TEAM_TOOLS: &str = "bash, read";

/// File tools, used when the operator marks a teammate as data-capable and does not specify a
/// custom tool list.
pub const DEFAULT_DATA_TOOLS: &str = "read, write, edit, bash, glob, grep";

/// Input for creating or updating a named bot in SQLite.
#[derive(Debug, Clone, Default)]
pub struct PersistTeammateInput {
    pub name: String,
    pub display_name: Option<String>,
    /// Omitted (`None`) preserves the existing bot's description on update or defaults to `""` on create.
    pub description: Option<String>,
    pub system_prompt: String,
    pub rules: Option<String>,
    pub icon: Option<String>,
    pub tools: Option<String>,
    pub skills: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<BotAvatarSpec>,
    pub inbox_enabled: Option<bool>,
    pub data_capable: bool,
    pub claim_tags: Option<String>,
    /// The personality to assign. Omitted on create, a stable default is assigned; omitted on
    /// update, the existing one is kept. A bot that has one can never be given another.
    pub temperament: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    /// The capability tier to use: fast, balanced or deep. Omitted, the existing tier is kept, and
    /// a new peer bot defaults to `gpt-6.2-sol` unless a tier or model is chosen.
    pub model_tier: Option<String>,
    pub effort: Option<String>,
    /// What this bot owns (deliverables and definition of done).
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval.
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier (`hand_over`, `review`, `approve`); defaults to `review` on create.
    pub oversight: Option<String>,
    /// Required proof of work before reporting completion.
    pub proof_requirements: Option<String>,
    /// Optional Space id this bot is attached to. Empty string clears it.
    pub space_id: Option<String>,
    /// Optional Space Lead flag when `space_id` is set.
    pub space_lead: Option<bool>,
    /// Create only: fail instead of overwriting a bot with the same id.
    pub create: bool,
}

/// Work the operator (or another agent) wants a named teammate to take.
#[derive(Debug, Clone)]
pub struct AssignWorkInput {
    pub agent_id: String,
    pub message: String,
}

/// Persisted assignment attributable to a chosen teammate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignmentRecord {
    pub assignment_id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub conversation_id: String,
    pub from: String,
    pub to: String,
    pub message: String,
}

#[cfg(test)]
#[path = "team_ops_tests.rs"]
mod tests;
