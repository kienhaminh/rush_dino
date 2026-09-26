//! Kill switch and auto-pause of failing cron jobs and Agents.
mod auto_pause;
mod kill_switch;

pub use auto_pause::{AutoPause, ItemHealth, ItemKind, AUTO_PAUSED_FAILURES};
pub use kill_switch::{KillSwitch, KillSwitchState};

use rushdino_common::AppError;

pub const KILL_SWITCH: &str = "kill_switch";
pub const AGENT_PAUSED: &str = "agent_paused";

pub fn halted() -> AppError {
    AppError::Halted(format!("{KILL_SWITCH}: autonomous work is halted"))
}

pub fn agent_paused(agent: &str) -> AppError {
    AppError::Halted(format!("{AGENT_PAUSED}: agent {agent} is paused"))
}

pub fn is_halted(error: &AppError) -> bool {
    matches!(error, AppError::Halted(message) if message.starts_with(KILL_SWITCH))
}

pub struct Safety {
    pub kill_switch: std::sync::Arc<KillSwitch>,
    pub auto_pause: std::sync::Arc<AutoPause>,
}
