//! Strict, bounded reply envelope for the test-mode coder fixture protocol.

use serde::{Deserialize, Serialize};

use super::FixtureModel;

const MAX_REPLY_BYTES: usize = 65_536;
const MAX_TOKENS: u64 = i64::MAX as u64;
const MAX_COST_USD: f64 = i64::MAX as f64 / 1_000_000.0;

/// A sanitized coder fixture reply. `scope_observed` records only the fixture's
/// observation and is not evidence of OS-level isolation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoderReply {
    pub protocol_version: u32,
    #[serde(default)]
    pub effective_model: Option<FixtureModel>,
    #[serde(default)]
    pub actual_tokens: Option<u64>,
    #[serde(default)]
    pub actual_cost_usd: Option<f64>,
    pub outcome: CoderOutcomeKind,
    /// The fixture's own scope observation; this does not claim OS isolation.
    pub scope_observed: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoderOutcomeKind {
    Candidate,
    Blocked,
}

/// Parse the bounded coder reply and reject usage values that cannot be stored in
/// the durable accounting ledger. All parse errors are fixed codes and never echo
/// untrusted fixture output.
pub fn parse_coder_reply(bytes: &[u8]) -> Result<CoderReply, &'static str> {
    if bytes.len() > MAX_REPLY_BYTES {
        return Err("coder_reply_too_large");
    }
    let reply: CoderReply = serde_json::from_slice(bytes).map_err(|_| "invalid_coder_reply")?;
    if reply.protocol_version != 1
        || reply
            .actual_tokens
            .is_some_and(|tokens| tokens > MAX_TOKENS)
        || reply
            .actual_cost_usd
            .is_some_and(|cost| !cost.is_finite() || !(0.0..=MAX_COST_USD).contains(&cost))
    {
        return Err("invalid_coder_reply");
    }
    Ok(reply)
}

#[cfg(test)]
#[path = "coder_tests.rs"]
mod tests;
