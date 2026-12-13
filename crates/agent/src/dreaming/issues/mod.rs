//! Workload-specific investigations. Only original, attributable observations may reach
//! consolidation. A review can nominate evidence but can never install instructions.
mod evidence;
mod investigate;
mod queue;

pub(super) use investigate::Investigator;
pub(super) use queue::{collect_if_dirty, pending, sync_changes};

#[cfg(test)]
mod tests;
