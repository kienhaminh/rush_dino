mod live_status;
mod types;

pub use live_status::derive_agent_statuses;
pub use types::{AgentActivity, AgentLiveStatus, AgentMood, AgentOutcome};

pub fn humanize_agent_name(raw: &str) -> String {
    raw.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut title = first.to_uppercase().to_string();
                    title.push_str(chars.as_str());
                    title
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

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
