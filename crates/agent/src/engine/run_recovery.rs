//! Server-owned run failure classification, recovery prompts, and bounded wake-up rules.

use std::time::Duration;

use rushdino_common::{models::TELEGRAM_DM_SOURCE, provider_failure::ProviderErrorKind, AppError};

pub const MAX_RECOVERY_ATTEMPTS: u8 = 1;

pub fn transient_retry_delay() -> Duration {
    if cfg!(test) {
        Duration::from_millis(50)
    } else {
        Duration::from_secs(2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryKind {
    TransientProvider,
    IterationLimit,
    LoopStall,
    RuntimeStep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryDecision {
    WakeMain { kind: RecoveryKind, summary: String },
    Skip,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

pub fn is_transient_provider_error(error: &AppError) -> bool {
    match error {
        AppError::ProviderFailed(failure) => matches!(
            failure.kind,
            ProviderErrorKind::RateLimited
                | ProviderErrorKind::Unavailable
                | ProviderErrorKind::ConnectFailed
                | ProviderErrorKind::StreamError
                | ProviderErrorKind::Timeout
                | ProviderErrorKind::FirstSignalTimeout
                | ProviderErrorKind::StreamStalled
        ),
        AppError::Provider(msg) => {
            let lower = msg.to_ascii_lowercase();
            const NON_TRANSIENT: &[&str] = &[
                "400",
                "401",
                "403",
                "404",
                "invalid_api_key",
                "unauthorized",
                "authentication",
                "forbidden",
                "context_length",
                "invalid_request",
                "unsupported",
                "not configured",
                "provider is required",
            ];
            !NON_TRANSIENT.iter().any(|marker| lower.contains(marker))
        }
        _ => false,
    }
}

/// False when the same turn would only end in the same error: the provider turned the request
/// down, or something the bot needs is not set up.
pub fn can_succeed_later(error: &AppError) -> bool {
    match error {
        AppError::ProviderFailed(_) | AppError::Provider(_) => is_transient_provider_error(error),
        AppError::Agent(msg) => !is_final_agent_error(msg),
        AppError::Halted(..)
        | AppError::Refused { .. }
        | AppError::Validation(_)
        | AppError::NotFound(_)
        | AppError::Config(_) => false,
        _ => true,
    }
}

fn is_final_agent_error(msg: &str) -> bool {
    const NON_RECOVERABLE: &[&str] = &[
        "aborted",
        "canceled",
        "cancelled",
        "session reset",
        "outcome unknown",
        "not run again",
        "invalid approval",
        "approval",
        "unauthorized",
        "authentication",
        "api key",
        "invalid_api_key",
        "no provider",
        "not configured",
        "missing provider",
    ];
    let lower = msg.to_ascii_lowercase();
    NON_RECOVERABLE.iter().any(|marker| lower.contains(marker))
}

pub fn humanize_error_summary(error: &AppError) -> String {
    match error {
        AppError::ProviderFailed(failure) => {
            let status = failure
                .http_status
                .map(|code| format!(" (HTTP {code})"))
                .unwrap_or_default();
            format!("provider {} error{status}", failure.kind.as_str())
        }
        AppError::Agent(msg) if msg.contains("tool-call limit") => {
            "reached the per-run tool-call limit".to_owned()
        }
        AppError::Agent(msg) if msg.contains("repeated tool calls") => {
            "stopped after repeating the same tool call".to_owned()
        }
        other => {
            let fallback;
            let raw = match other {
                AppError::Agent(msg) => msg.as_str(),
                _ => {
                    fallback = other.to_string();
                    fallback.as_str()
                }
            };
            let first_line = raw.lines().next().unwrap_or("").trim();
            if first_line.is_empty() {
                "runtime step failed".to_owned()
            } else {
                truncate_chars(first_line, 240)
            }
        }
    }
}

pub fn classify_main_failure(
    error: &AppError,
    aborted: bool,
    attempt: u8,
    auto_recovery: bool,
    conversation_source: &str,
    is_background: bool,
) -> RecoveryDecision {
    if !auto_recovery || aborted || attempt >= MAX_RECOVERY_ATTEMPTS || is_background {
        return RecoveryDecision::Skip;
    }
    if !matches!(
        conversation_source,
        "desktop" | "session" | TELEGRAM_DM_SOURCE
    ) {
        return RecoveryDecision::Skip;
    }
    if matches!(
        error,
        AppError::Halted(..)
            | AppError::Validation(_)
            | AppError::NotFound(_)
            | AppError::Conflict(_)
            | AppError::Refused { .. }
            | AppError::Config(_)
            | AppError::Migrate(_)
            | AppError::Io(_)
            | AppError::Db(_)
    ) {
        return RecoveryDecision::Skip;
    }

    match error {
        AppError::ProviderFailed(_) | AppError::Provider(_) => {
            if is_transient_provider_error(error) {
                RecoveryDecision::WakeMain {
                    kind: RecoveryKind::TransientProvider,
                    summary: humanize_error_summary(error),
                }
            } else {
                RecoveryDecision::Skip
            }
        }
        AppError::Agent(msg) => {
            if is_final_agent_error(msg) {
                return RecoveryDecision::Skip;
            }
            let lower = msg.to_ascii_lowercase();
            let kind = if lower.contains("tool-call limit") {
                RecoveryKind::IterationLimit
            } else if lower.contains("repeated tool calls") {
                RecoveryKind::LoopStall
            } else {
                RecoveryKind::RuntimeStep
            };
            RecoveryDecision::WakeMain {
                kind,
                summary: humanize_error_summary(error),
            }
        }
        _ => RecoveryDecision::Skip,
    }
}

pub fn build_main_recovery_prompt(
    kind: RecoveryKind,
    failed_run_id: &str,
    original_request: &str,
    error_summary: &str,
) -> String {
    let bounded_request = truncate_chars(original_request.trim(), 1200);
    let mode_hint = match kind {
        RecoveryKind::TransientProvider => {
            include_str!("../../../catalog/prompts/recovery/transient.md")
        }
        RecoveryKind::IterationLimit => {
            include_str!("../../../catalog/prompts/recovery/limit.md")
        }
        RecoveryKind::LoopStall => {
            include_str!("../../../catalog/prompts/recovery/stall.md")
        }
        RecoveryKind::RuntimeStep => include_str!("../../../catalog/prompts/recovery/runtime.md"),
    };
    format!(
        include_str!("../../../catalog/prompts/recovery/main.md"),
        failed_run_id = failed_run_id,
        mode_hint = mode_hint,
        error_summary = error_summary,
        bounded_request = bounded_request
    )
}

/// Blocker body for a teammate task that failed after the server's retry. `for_main` picks the
/// wording for Main, which answers the operator; any other bot gave the task out and recovers it
/// through its own teammates or reports up to whoever gave it the work.
pub fn build_teammate_blocker_message(
    agent_name: &str,
    task_excerpt: &str,
    error_summary: &str,
    for_main: bool,
) -> String {
    let bounded_task = truncate_chars(task_excerpt.trim(), 400);
    if for_main {
        return format!(
            include_str!("../../../catalog/prompts/recovery/main-blocker.md"),
            agent_name = agent_name,
            error_summary = error_summary,
            bounded_task = bounded_task
        );
    }
    format!(
        include_str!("../../../catalog/prompts/recovery/peer-blocker.md"),
        agent_name = agent_name,
        error_summary = error_summary,
        bounded_task = bounded_task,
        ASSIGNER_RECOVERY = ASSIGNER_RECOVERY
    )
}

/// What a bot that gave out a failed or interrupted task is asked to do. Its final answer is a
/// reply to the blocker, so it neither wakes the teammate nor reaches anyone above it.
const ASSIGNER_RECOVERY: &str = include_str!("../../../catalog/prompts/recovery/assigner.md");

/// Blocker body for teammate tasks of one mission cut off by a server restart, reload or
/// shutdown, as `(teammate, task)` pairs. The tasks are not replayed (their tool steps may already
/// have happened), so the recipient decides how to finish them; `for_main` as in
/// [`build_teammate_blocker_message`].
pub fn build_teammate_interrupted_message(tasks: &[(&str, &str)], for_main: bool) -> String {
    let names = tasks
        .iter()
        .map(|(agent, _)| format!("`{agent}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let list = tasks
        .iter()
        .map(|(agent, task)| format!("- `{agent}`: {}", truncate_chars(task.trim(), 400)))
        .collect::<Vec<_>>()
        .join("\n");
    let next = if for_main {
        include_str!("../../../catalog/prompts/recovery/main-interrupted.md").to_owned()
    } else {
        format!(
            include_str!("../../../catalog/prompts/recovery/peer-interrupted.md"),
            ASSIGNER_RECOVERY = ASSIGNER_RECOVERY
        )
    };
    format!(
        include_str!("../../../catalog/prompts/recovery/interrupted.md"),
        names = names,
        list = list,
        next = next
    )
}

#[cfg(test)]
#[path = "run_recovery_tests.rs"]
mod tests;
