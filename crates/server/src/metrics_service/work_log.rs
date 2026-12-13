//! Bot work intervals and their deterministic Dream signals.
pub use rushdino_agent::dreaming::signals::BotTask;

pub(super) use rushdino_agent::dreaming::signals::recent;

#[cfg(test)]
#[path = "work_log_tests.rs"]
mod tests;
