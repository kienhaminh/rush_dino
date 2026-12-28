mod live_status;
mod types;

pub use live_status::derive_agent_statuses;
pub use types::{AgentActivity, AgentLiveStatus, AgentMood, AgentOutcome};

pub use rushdino_common::bot_identity::humanize_agent_name;

#[cfg(test)]
use crate::{
    agent_message_store::AgentMessageState, runtime::RunState, safety::ItemHealth,
    system_broker::InputRequest,
};
#[cfg(test)]
use live_status::{derive_agent_live_status, latest_outcome};
#[cfg(test)]
use types::{ActiveMessageSignal, ActiveRunSignal};

#[cfg(test)]
#[path = "agent_progress_tests.rs"]
mod tests;
