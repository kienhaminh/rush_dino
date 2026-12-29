//! The schema of chat widgets: the interactive views bots send with `send_user(ui: …)`,
//! ```` ```ui ```` fences and `render_ui`, which the desktop draws natively.
//!
//! One schema serves both sides. The agent calls [`check`] and refuses a spec with any issue,
//! so the bot fixes it; the desktop calls [`parse`] and draws what it can, so one bad value
//! or node never costs the whole widget.

mod check;
pub mod data;
pub mod expr;
mod lenient;
pub mod links;
pub mod markdown;
mod parse;
mod types;

pub use check::check;
pub use parse::{parse, parse_yaml, Parsed, MAX_DEPTH, MAX_NODES};
pub use types::*;

#[cfg(test)]
mod data_tests;
#[cfg(test)]
mod tests;
