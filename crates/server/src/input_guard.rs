//! Shared size and prompt-injection safety checks for inbound user and channel text.

use rushdino_common::{AppError, Result};
use rushdino_security::{
    taint::TaintLevel,
    validation::{check_body_size, scan_prompt_injection},
};

/// Rejects oversized messages and malicious prompt-injection payloads before an agent sees them.
pub(crate) fn validate_inbound_text(text: &str) -> Result<()> {
    check_body_size(text.len())
        .map_err(|err| AppError::Validation(format!("message too large: {err}")))?;

    let scan = scan_prompt_injection(text);
    if scan.taint >= TaintLevel::Malicious {
        tracing::warn!(
            score = scan.score,
            matched = ?scan.matched,
            "prompt injection detected in inbound text — rejecting"
        );
        return Err(AppError::Validation(
            "Message rejected by RushDino safety filter.".into(),
        ));
    }
    if scan.taint == TaintLevel::Suspicious {
        tracing::warn!(
            score = scan.score,
            matched = ?scan.matched,
            "suspicious prompt injection signal — proceeding with caution"
        );
    }
    Ok(())
}
