//! Operator team operations for bot management and direct chat.

mod bot_access;
mod bot_admin;
mod direct_message;
mod directory;
mod teammates;
mod validation;

pub(crate) use bot_access::authorize_artifacts;
pub use bot_access::{
    authorize_channel_change, ensure_operator_turn, ensure_operator_turn_to, is_operator_turn,
};
pub use bot_admin::{BotAdmin, BotSummary};

pub(crate) use directory::search_teammates;
pub use teammates::{
    create_agent, create_agent_for_caller, list_teammates, persist_teammate,
    persist_teammate_async, update_agent_for_caller, BotCapabilityContext,
};
pub use validation::{
    assign_temperament, default_temperament, normalize_agent_name, teammate_is_data_capable,
    validate_capabilities, validate_description, validate_display_name, validate_effort,
    validate_model_tier, validate_team_role, validate_temperament, DEFAULT_TEMPERAMENTS,
};

#[cfg(test)]
use crate::agent_manager::AgentManager;
use crate::agent_manager::BotAvatarSpec;

/// Inbox sender identity for direct operator messages.
pub const OPERATOR_ID: &str = "operator";

/// Input for creating or updating a named bot in SQLite.
#[derive(Debug, Clone, Default, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PersistTeammateInput {
    pub name: String,
    /// Only apply an edit to the profile version returned by the preceding read.
    pub expected_revision: Option<String>,
    #[schemars(length(max = 40), regex(pattern = rushdino_common::bot_identity::NAME_OR_TITLE_PATTERN))]
    pub display_name: Option<String>,
    /// Public job title shown beside the name. Empty string clears it.
    #[serde(alias = "position")]
    #[schemars(length(max = 40), regex(pattern = rushdino_common::bot_identity::NAME_OR_TITLE_PATTERN))]
    pub team_role: Option<String>,
    /// One-line scope for the team roster. Omission preserves the current value.
    pub description: Option<String>,
    /// Editable instructions.md body including duties, without the generated identity.
    /// Omit to preserve it, send an empty string to clear it.
    pub system_prompt: Option<String>,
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

/// A direct message from the operator to one teammate.
#[derive(Debug, Clone)]
pub struct DirectMessageInput {
    pub agent_id: String,
    pub message: String,
}

/// A durable receipt for an operator message.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectMessageReceipt {
    #[serde(alias = "assignmentId")]
    pub message_id: String,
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
