//! Operator team operations: persist teammates, assign work, and hand off tasks.
//!
//! These functions are the shipped persist / assign / handoff path used by the
//! HTTP API, CLI, and desktop HQ. In-chat lifecycle actions also check the operator’s intent.

mod assign;
mod bot_access;
mod bot_admin;
mod teammates;
mod validation;

pub use assign::assign_work;
pub(crate) use assign::{assign_work_with_root, AssignmentRoute};
pub(crate) use bot_access::is_peer_operator_turn;
pub use bot_access::{
    ensure_main_operator_turn, ensure_main_operator_turn_to, is_main_operator_turn,
};
pub use bot_admin::{BotAdmin, BotSummary};
pub use teammates::{
    create_agent, create_agent_for_caller, list_teammates, persist_teammate,
    persist_teammate_async, update_agent_for_caller, BotCapabilityContext,
};
pub use validation::{
    assign_temperament, default_temperament, normalize_agent_name, teammate_is_data_capable,
    validate_capabilities, validate_description, validate_display_name, validate_effort,
    validate_model_tier, validate_team_role, validate_temperament, DEFAULT_TEMPERAMENTS,
};

use crate::agent_manager::BotAvatarSpec;
#[cfg(test)]
use crate::{
    agent_manager::AgentManager, agent_message_store::AgentMessageStore,
    conversation::ConversationManager,
};

/// Inbox sender identity for work assigned by the human operator.
pub const OPERATOR_ID: &str = "operator";

/// Input for creating or updating a named bot in SQLite.
#[derive(Debug, Clone, Default, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PersistTeammateInput {
    pub name: String,
    pub display_name: Option<String>,
    /// Short position tag shown beside the bot's name (e.g. "Media Lead", "Trưởng nhóm Media").
    #[serde(alias = "position")]
    pub team_role: Option<String>,
    /// Omitted (`None`) preserves the existing bot's description on update or defaults to `""` on create.
    pub description: Option<String>,
    /// Editable personality text. Omit to preserve it, send an empty string to clear it.
    pub system_prompt: Option<String>,
    pub rules: Option<String>,
    pub icon: Option<String>,
    pub skills: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<BotAvatarSpec>,
    pub inbox_enabled: Option<bool>,
    #[serde(default)]
    pub data_capable: bool,
    /// The personality to assign. Omitted on create, a stable default is assigned; omitted on
    /// update, the existing one is kept. A bot that has one can never be given another.
    pub temperament: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    /// The capability tier to use: fast, balanced or deep. Omitted, the existing tier is kept;
    /// a new bot with no tier or model inherits the active profile's model.
    pub model_tier: Option<String>,
    pub effort: Option<String>,
    /// Create only: fail instead of overwriting a bot with the same id.
    #[serde(default)]
    pub create: bool,
    /// New bots only: `false` keeps a new bot from greeting the operator first
    /// (`crate::bot_greeting`). Omitted, a new bot greets.
    pub greet: Option<bool>,
}

/// Work the operator (or another agent) wants a named teammate to take.
#[derive(Debug, Clone)]
pub struct AssignWorkInput {
    pub agent_id: String,
    pub message: String,
}

/// Persisted assignment attributable to a chosen teammate.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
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
