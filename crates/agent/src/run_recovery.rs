//! Server-owned run failure classification, recovery prompts, and bounded wake-up rules.

use std::time::Duration;

use rushdino_common::{provider_failure::ProviderErrorKind, AppError};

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
    WakeMain {
        kind: RecoveryKind,
        summary: String,
    },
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
    if !(conversation_source == "desktop" || conversation_source == "session") {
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
            let lower = msg.to_ascii_lowercase();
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
            if NON_RECOVERABLE.iter().any(|marker| lower.contains(marker)) {
                return RecoveryDecision::Skip;
            }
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
            "The previous run failed due to a transient provider/network interruption."
        }
        RecoveryKind::IterationLimit => {
            "The previous run stopped because it reached the per-run tool-call iteration limit."
        }
        RecoveryKind::LoopStall => {
            "The previous run stopped because the same tool call repeated without progress."
        }
        RecoveryKind::RuntimeStep => {
            "The previous run stopped unexpectedly on a runtime step."
        }
    };
    format!(
        "Server recovery wake-up for failed run `{failed_run_id}`.\n\
         {mode_hint}\n\
         Failure summary: {error_summary}\n\n\
         Original operator request:\n\
         {bounded_request}\n\n\
         Recovery instructions:\n\
         1. Never replay risky or mutating shell commands whose prior outcome is uncertain, and never repeat the exact failing command that caused a stall.\n\
         2. If a safe, simpler alternative approach (or focused delegation to a teammate) can finish the request cleanly, briefly inform the operator via `send_user` and proceed.\n\
         3. Otherwise, proactively reply to the operator in the same language as their request: summarize what was already checked or completed, clearly explain what blocked completion, and offer concrete next options."
    )
}

pub fn build_teammate_blocker_message(
    agent_name: &str,
    task_excerpt: &str,
    error_summary: &str,
) -> String {
    let bounded_task = truncate_chars(task_excerpt.trim(), 400);
    format!(
        "Teammate `{agent_name}` failed to finish an inbox task after server-side recovery checks.\n\
         Error: {error_summary}\n\
         Task excerpt: {bounded_task}\n\n\
         Please recover this task (choose a safer/simpler approach or reassign if appropriate), or proactively update the operator in their language with what was tried and what help is needed."
    )
}

pub fn fallback_recovery_notice(error_summary: &str) -> String {
    let summary = truncate_chars(error_summary.trim(), 200);
    format!(
        "Automatic recovery could not complete this request ({summary}). Please review the latest state or retry with a narrower request."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::provider_failure::ProviderFailure;

    #[test]
    fn transient_provider_error_filters_permanent_and_non_provider_errors() {
        for kind in [
            ProviderErrorKind::RateLimited,
            ProviderErrorKind::Unavailable,
            ProviderErrorKind::ConnectFailed,
            ProviderErrorKind::StreamError,
            ProviderErrorKind::Timeout,
            ProviderErrorKind::FirstSignalTimeout,
            ProviderErrorKind::StreamStalled,
        ] {
            let err = AppError::ProviderFailed(ProviderFailure {
                kind,
                http_status: Some(503),
                message: "upstream down".into(),
            });
            assert!(is_transient_provider_error(&err), "{kind:?}");
        }

        for kind in [
            ProviderErrorKind::Rejected,
            ProviderErrorKind::AccountVerificationRequired,
            ProviderErrorKind::FreeTierRestricted,
        ] {
            let err = AppError::ProviderFailed(ProviderFailure {
                kind,
                http_status: Some(400),
                message: "bad request".into(),
            });
            assert!(!is_transient_provider_error(&err), "{kind:?}");
        }

        assert!(is_transient_provider_error(&AppError::Provider(
            "connection reset by peer".into()
        )));
        assert!(!is_transient_provider_error(&AppError::Provider(
            "401 invalid_api_key".into()
        )));
        assert!(!is_transient_provider_error(&AppError::Provider(
            "Provider is required".into()
        )));
        assert!(!is_transient_provider_error(&AppError::Validation(
            "invalid input".into()
        )));
    }

    #[test]
    fn classify_main_failure_respects_bounds_and_non_recoverable_guards() {
        let iter_err = AppError::Agent("Agent reached its tool-call limit".into());
        assert_eq!(
            classify_main_failure(&iter_err, false, 0, true, "desktop", false),
            RecoveryDecision::WakeMain {
                kind: RecoveryKind::IterationLimit,
                summary: "reached the per-run tool-call limit".into(),
            }
        );

        let stall_err = AppError::Agent("Agent stopped after repeated tool calls".into());
        assert_eq!(
            classify_main_failure(&stall_err, false, 0, true, "session", false),
            RecoveryDecision::WakeMain {
                kind: RecoveryKind::LoopStall,
                summary: "stopped after repeating the same tool call".into(),
            }
        );

        let transient_err = AppError::ProviderFailed(ProviderFailure {
            kind: ProviderErrorKind::Timeout,
            http_status: None,
            message: "timed out".into(),
        });
        assert_eq!(
            classify_main_failure(&transient_err, false, 0, true, "desktop", false),
            RecoveryDecision::WakeMain {
                kind: RecoveryKind::TransientProvider,
                summary: "provider timeout error".into(),
            }
        );

        let runtime_err = AppError::Agent("worker panicked while parsing tool response".into());
        assert_eq!(
            classify_main_failure(&runtime_err, false, 0, true, "desktop", false),
            RecoveryDecision::WakeMain {
                kind: RecoveryKind::RuntimeStep,
                summary: "worker panicked while parsing tool response".into(),
            }
        );

        // Bounds & guards
        assert_eq!(
            classify_main_failure(&iter_err, false, 1, true, "desktop", false),
            RecoveryDecision::Skip
        );
        assert_eq!(
            classify_main_failure(&iter_err, true, 0, true, "desktop", false),
            RecoveryDecision::Skip
        );
        assert_eq!(
            classify_main_failure(&iter_err, false, 0, false, "desktop", false),
            RecoveryDecision::Skip
        );
        assert_eq!(
            classify_main_failure(&iter_err, false, 0, true, "desktop", true),
            RecoveryDecision::Skip
        );
        assert_eq!(
            classify_main_failure(&iter_err, false, 0, true, "telegram", false),
            RecoveryDecision::Skip
        );

        // Non-recoverable variants & agent approval/auth refusals
        assert_eq!(
            classify_main_failure(
                &AppError::Halted(
                    rushdino_common::HaltReason::AgentPaused,
                    "agent paused".into()
                ),
                false,
                0,
                true,
                "desktop",
                false,
            ),
            RecoveryDecision::Skip
        );
        assert_eq!(
            classify_main_failure(
                &AppError::Agent("Approval recovery: outcome unknown, not run again".into()),
                false,
                0,
                true,
                "desktop",
                false,
            ),
            RecoveryDecision::Skip
        );
        assert_eq!(
            classify_main_failure(
                &AppError::Agent("run aborted before output publication".into()),
                false,
                0,
                true,
                "desktop",
                false,
            ),
            RecoveryDecision::Skip
        );
    }

    #[test]
    fn prompt_and_notice_truncate_utf8_safely() {
        let vietnamese = "Kiểm tra lại hệ thống và báo cáo chi tiết tiếng Việt có dấu. ".repeat(40);
        let prompt = build_main_recovery_prompt(
            RecoveryKind::IterationLimit,
            "run-123",
            &vietnamese,
            "reached the per-run tool-call limit",
        );
        assert!(prompt.contains("run-123"));
        assert!(prompt.contains("Never replay risky or mutating shell commands"));
        assert!(prompt.contains("..."));

        let blocker = build_teammate_blocker_message(
            "tech-researcher",
            &vietnamese,
            "provider timeout error",
        );
        assert!(blocker.contains("tech-researcher"));
        assert!(blocker.contains("provider timeout error"));

        let notice = fallback_recovery_notice(&vietnamese);
        assert!(notice.starts_with("Automatic recovery could not complete this request"));
        assert!(notice.contains("..."));
    }
}
