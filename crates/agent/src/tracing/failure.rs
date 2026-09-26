use super::types::FailureClass;

pub fn classify(message: &str, fallback: Option<FailureClass>) -> Option<FailureClass> {
    let text = message.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    if has(&["kill_switch", "kill switch", "killed"]) {
        Some(FailureClass::Killed)
    } else if has(&["cancel"]) {
        Some(FailureClass::Cancelled)
    } else if has(&[
        "budget_exceeded",
        "budget_exhausted",
        "budget exceeded",
        "spend cap",
    ]) {
        Some(FailureClass::BudgetExceeded)
    } else if has(&["timed out", "timeout", "deadline"]) {
        Some(FailureClass::Timeout)
    } else if has(&["attempt_limit", "attempt limit", "retries exhausted"]) {
        Some(FailureClass::RetriesExhausted)
    } else if has(&["loop_stall", "loop detected", "stalled", "stall detected"]) {
        Some(FailureClass::LoopStall)
    } else if has(&["provider error"]) {
        Some(FailureClass::ProviderError)
    } else if has(&["[tool_error", "tool error"]) {
        Some(FailureClass::ToolError)
    } else {
        fallback
    }
}
